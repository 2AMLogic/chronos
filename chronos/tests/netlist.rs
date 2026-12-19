//! The `chronos::netlist` front end against the gate-level fixtures in
//! `fixtures/` and the Liberty library they share.
//!
//! Every expected span is located by `span_of`, which counts lines and
//! characters from the start of the source on its own, and every shape is
//! written out by hand from the fixture files, so none of these tests take the
//! reader's word.

use std::error::Error;
use std::fs;
use std::path::Path;

use chronos::liberty::{parse as parse_library, Direction, Library, Pos, Span};
use chronos::netlist::{link, parse, LinkError, Module, NetId, Netlist, Terminal};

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
                .map(|c| (c.pin, c.net.as_ref().map(|n| n.name)))
                .collect();
            let expected: Vec<(&str, Option<&str>)> = connections
                .iter()
                .map(|(pin, net)| (*pin, Some(*net)))
                .collect();
            assert_eq!(pins, expected, "{name_}");
            for connection in &instance.connections {
                assert_eq!(text_at(&src, connection.pin_span)?, connection.pin);
                let reference = connection.net.as_ref().expect("connected");
                assert_eq!(text_at(&src, reference.span)?, reference.name);
                assert!(reference.index.is_none());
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
                assert_eq!(
                    netlist.nets[tied.0].name,
                    connection.net.as_ref().expect("net").name
                );
            }
        }
        for (index, net) in netlist.nets.iter().enumerate() {
            let id = NetId(index);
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
    let a = u1.connections[0].net.as_ref().ok_or("net")?;
    assert_eq!((a.name, a.index), ("d", Some(2)));
    assert_eq!(text_at(&src, a.span)?, "d[2]");
    assert_eq!(text_at(&src, a.name_span)?, "d");
    let zn = u1.connections[1].net.as_ref().ok_or("net")?;
    assert_eq!((zn.name, zn.index), ("w", Some(0)));
    assert_eq!(zn.span, span_of(&src, "w[0]", 0)?);
    let escaped = module.instance("u2").ok_or("u2")?.connections[1]
        .net
        .as_ref()
        .ok_or("net")?;
    assert_eq!((escaped.name, escaped.index), ("odd+net", None));
    assert_eq!(text_at(&src, escaped.span)?, "\\odd+net");

    let netlist = link(module, &library)?;
    assert_eq!(
        net_names(&netlist),
        [
            "y",
            r"\odd+net ",
            "d[2]",
            "w[0]",
            "s[1]",
            "z[0]",
            "d[0]",
            "z[1]"
        ]
    );
    assert!(netlist.nets.iter().all(|net| !net.implicit));
    for absent in ["d", "d[1]", "w", "w[1]", "s", "z"] {
        assert!(netlist.net(absent).is_none(), "{absent}");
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
    assert_eq!(net_names(&netlist), ["a", "b", "q[0]", "q[1]"]);
    let q0 = net(&netlist, "q[0]")?;
    assert_eq!(netlist.name(q0.driver.expect("driven")), "n0.ZN");
    assert_eq!(names(&netlist, &q0.loads), ["q[0]"]);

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
        assert_eq!(netlist.nets.len(), 1);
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
    assert!(module.instances[0].connections[0].net.is_none());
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
        ("module m ();\n  assign p = q;\nendmodule", "assign", 0, "expected a port or net declaration, an instance or 'endmodule', found 'assign'"),
        ("module m (p, p);\n  input p;\nendmodule", "p", 1, "port 'p' appears twice in the port list"),
        ("module m (p, q);\n  input p;\nendmodule", "q", 0, "port 'q' has no input, output or inout declaration"),
        ("module m (p);\n  input p, q;\nendmodule", "q", 0, "'q' is declared as input but is not in the port list"),
        ("module m ();\n  wire a;\n  wire a;\nendmodule", "a", 1, "net 'a' is declared twice"),
        ("module m ();\n  BUF u1 ();\n  BUF u1 ();\nendmodule", "u1", 1, "instance 'u1' is declared twice"),
        ("module m (p);\n  input p;\n  BUF u1 (xx, yy);\nendmodule", "xx", 0, "expected '.', starting a named port connection, found 'xx'"),
        ("module m (p);\n  input p;\n  BUF u1 (.A(1'b0), .Z(q));\nendmodule", "1'b0", 0, "expected a net name, found the number 1'b0"),
        ("module m ();\n  wire [x:0] b;\nendmodule", "x", 0, "expected a decimal bit index, found 'x'"),
        ("module m ();\n  wire [4'hF:0] b;\nendmodule", "4'hF", 0, "expected a decimal bit index, found the number 4'hF"),
        ("module m ();\n  wire [99999999999999999999:0] b;\nendmodule", "99999999999999999999", 0, "bit index 99999999999999999999 is too large"),
        ("module input ();\nendmodule", "input", 0, "expected a module name, found the reserved word 'input'"),
        ("module m ();\n  \"text\";\nendmodule", "\"text\"", 0, "expected a port or net declaration, an instance or 'endmodule', found a string literal"),
        ("module m ();\n  x \"abc", "\"abc", 0, "unterminated string literal"),
        ("module m ();\n  \\ ;\nendmodule", "\\", 0, "malformed escaped identifier: a backslash must be followed by printable characters"),
        ("module m (p);\n  input p;\n  BUF ();\nendmodule", "(", 1, "expected an instance name, found '('"),
        ("module m (p);\n  input p;\n  BUF u1 (.A(p;\nendmodule", ";", 2, "expected ')' after the connection, found ';'"),
        ("module m (p);\n  input p;\n  BUF u1 (.A(p), .Z(q);\nendmodule", ";", 2, "expected ',' between named port connections, found ';'"),
        ("module m (input p,); endmodule", ")", 0, "expected a port name, found ')'"),
        ("module m ();\n  )\nendmodule", ")", 1, "expected a port or net declaration, an instance or 'endmodule', found ')'"),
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
    for src in [
        fixture("inv_chain")?,
        fixture("comb_mux_adder")?,
        fixture("reg_to_reg")?,
        bus_bits()?,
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
