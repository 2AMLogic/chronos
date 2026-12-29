//! The `chronos::graph` timing graph against the gate-level fixtures in
//! `fixtures/` and the Liberty library they share.
//!
//! Every vertex, edge, sense, level and check expected below is written out by
//! hand from the fixture `.v` files and `fixtures/README.md`, so none of these
//! tests take the graph's word for its own shape. The random netlists at the
//! end check invariants only: that every graph levelizes or reports a loop,
//! and that nothing panics.

use std::error::Error;
use std::fs;
use std::path::Path;

use chronos::graph::{
    build, build_with, CornerGraph, Edge, EdgeId, EdgeKind, GraphError, GraphOptions, TimingGraph,
    VertexId,
};
use chronos::liberty::{parse as parse_library, Library, TimingSense, TimingType};
use chronos::netlist::{link, parse, Module, NetId, Netlist, Terminal};

type R<T> = Result<T, Box<dyn Error>>;

const NET: &str = "net";
const POSITIVE: &str = "positive_unate combinational";
const NEGATIVE: &str = "negative_unate combinational";
const NON_UNATE: &str = "non_unate combinational";
const EDGE: &str = "non_unate rising_edge";

/// An edge as the fixtures describe it: where it leads, and `net` or the sense
/// and type of its arc.
type Step = (&'static str, &'static str, &'static str);

struct Shape {
    /// The vertices in the graph's order.
    vertices: &'static [&'static str],
    /// Vertices, net edges and cell edges.
    counted: (usize, usize, usize),
    edges: &'static [Step],
    /// Every vertex with its level.
    levels: &'static [(&'static str, usize)],
    start_points: &'static [&'static str],
    end_points: &'static [&'static str],
}

const SHAPES: [(&str, Shape); 3] = [
    (
        "inv_chain",
        Shape {
            vertices: &[
                "in1", "out1", "u1.A", "u1.ZN", "u2.A", "u2.ZN", "u3.A", "u3.ZN", "u4.A", "u4.ZN",
            ],
            counted: (10, 5, 4),
            edges: &[
                ("in1", "u1.A", NET),
                ("u1.A", "u1.ZN", NEGATIVE),
                ("u1.ZN", "u2.A", NET),
                ("u2.A", "u2.ZN", NEGATIVE),
                ("u2.ZN", "u3.A", NET),
                ("u3.A", "u3.ZN", NEGATIVE),
                ("u3.ZN", "u4.A", NET),
                ("u4.A", "u4.ZN", NEGATIVE),
                ("u4.ZN", "out1", NET),
            ],
            levels: &[
                ("in1", 0),
                ("u1.A", 1),
                ("u1.ZN", 2),
                ("u2.A", 3),
                ("u2.ZN", 4),
                ("u3.A", 5),
                ("u3.ZN", 6),
                ("u4.A", 7),
                ("u4.ZN", 8),
                ("out1", 9),
            ],
            start_points: &["in1"],
            end_points: &["out1"],
        },
    ),
    (
        "comb_mux_adder",
        Shape {
            vertices: &[
                "a", "b", "sel", "ci", "sum", "cout", "umux.A", "umux.B", "umux.S", "umux.Z",
                "ubuf.A", "ubuf.Z", "un1.A", "un1.B", "un1.ZN", "up.A", "up.B", "up.ZN", "uq.A",
                "uq.B", "uq.ZN", "usum.A", "usum.B", "usum.ZN", "uc.A", "uc.B", "uc.ZN",
            ],
            counted: (27, 16, 14),
            edges: &[
                ("a", "umux.A", NET),
                ("b", "umux.B", NET),
                ("sel", "umux.S", NET),
                ("ci", "un1.B", NET),
                ("ci", "uq.A", NET),
                ("umux.Z", "ubuf.A", NET),
                ("ubuf.Z", "un1.A", NET),
                ("ubuf.Z", "up.A", NET),
                ("un1.ZN", "up.B", NET),
                ("un1.ZN", "uq.B", NET),
                ("un1.ZN", "uc.A", NET),
                ("un1.ZN", "uc.B", NET),
                ("up.ZN", "usum.A", NET),
                ("uq.ZN", "usum.B", NET),
                ("usum.ZN", "sum", NET),
                ("uc.ZN", "cout", NET),
                ("umux.A", "umux.Z", POSITIVE),
                ("umux.B", "umux.Z", POSITIVE),
                ("umux.S", "umux.Z", NON_UNATE),
                ("ubuf.A", "ubuf.Z", POSITIVE),
                ("un1.A", "un1.ZN", NEGATIVE),
                ("un1.B", "un1.ZN", NEGATIVE),
                ("up.A", "up.ZN", NEGATIVE),
                ("up.B", "up.ZN", NEGATIVE),
                ("uq.A", "uq.ZN", NEGATIVE),
                ("uq.B", "uq.ZN", NEGATIVE),
                ("usum.A", "usum.ZN", NEGATIVE),
                ("usum.B", "usum.ZN", NEGATIVE),
                ("uc.A", "uc.ZN", NEGATIVE),
                ("uc.B", "uc.ZN", NEGATIVE),
            ],
            levels: &[
                ("a", 0),
                ("b", 0),
                ("sel", 0),
                ("ci", 0),
                ("umux.A", 1),
                ("umux.B", 1),
                ("umux.S", 1),
                ("un1.B", 1),
                ("uq.A", 1),
                ("umux.Z", 2),
                ("ubuf.A", 3),
                ("ubuf.Z", 4),
                ("un1.A", 5),
                ("up.A", 5),
                ("un1.ZN", 6),
                ("up.B", 7),
                ("uq.B", 7),
                ("uc.A", 7),
                ("uc.B", 7),
                ("up.ZN", 8),
                ("uq.ZN", 8),
                ("uc.ZN", 8),
                ("usum.A", 9),
                ("usum.B", 9),
                ("cout", 9),
                ("usum.ZN", 10),
                ("sum", 11),
            ],
            start_points: &["a", "b", "sel", "ci"],
            end_points: &["sum", "cout"],
        },
    ),
    (
        "reg_to_reg",
        Shape {
            vertices: &[
                "clk", "din", "dout", "ckbuf1.A", "ckbuf1.Z", "ckbuf2.A", "ckbuf2.Z", "ff1.CK",
                "ff1.D", "ff1.Q", "u1.A", "u1.ZN", "ubuf.A", "ubuf.Z", "ff2.CK", "ff2.D", "ff2.Q",
            ],
            counted: (17, 9, 6),
            edges: &[
                ("clk", "ckbuf1.A", NET),
                ("clk", "ckbuf2.A", NET),
                ("din", "ff1.D", NET),
                ("ckbuf1.Z", "ff1.CK", NET),
                ("ckbuf2.Z", "ff2.CK", NET),
                ("ff1.Q", "u1.A", NET),
                ("u1.ZN", "ubuf.A", NET),
                ("ubuf.Z", "ff2.D", NET),
                ("ff2.Q", "dout", NET),
                ("ckbuf1.A", "ckbuf1.Z", POSITIVE),
                ("ckbuf2.A", "ckbuf2.Z", POSITIVE),
                ("ff1.CK", "ff1.Q", EDGE),
                ("u1.A", "u1.ZN", NEGATIVE),
                ("ubuf.A", "ubuf.Z", POSITIVE),
                ("ff2.CK", "ff2.Q", EDGE),
            ],
            levels: &[
                ("clk", 0),
                ("din", 0),
                ("ckbuf1.A", 1),
                ("ckbuf2.A", 1),
                ("ff1.D", 1),
                ("ckbuf1.Z", 2),
                ("ckbuf2.Z", 2),
                ("ff1.CK", 3),
                ("ff2.CK", 3),
                ("ff1.Q", 4),
                ("ff2.Q", 4),
                ("u1.A", 5),
                ("dout", 5),
                ("u1.ZN", 6),
                ("ubuf.A", 7),
                ("ubuf.Z", 8),
                ("ff2.D", 9),
            ],
            start_points: &["clk", "din", "ff1.CK", "ff2.CK"],
            end_points: &["dout", "ff1.D", "ff2.D"],
        },
    ),
];

/// Two cross-coupled NAND gates, the classic latch: each output feeds back
/// into the other gate. Written for this repository.
const LATCH: &str = "module nand_latch (s, r, q, qn);\n  input  s, r;\n  output q, qn;\n  NAND2 u1 ( .A(r), .B(qn), .ZN(q)  );\n  NAND2 u2 ( .A(s), .B(q),  .ZN(qn) );\nendmodule\n";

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

fn library(src: &str) -> R<Library> {
    Ok(Library::from_ast(&parse_library(src)?)?)
}

/// A library of one cell, `cell`, whose pins are `pins`.
fn cell_library(cell: &str, pins: &str) -> R<Library> {
    library(&format!(
        "library (synthetic) {{\n  time_unit : \"1ps\"; capacitive_load_unit (1, ff); voltage_unit : \"1V\";\n  current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";\n  cell ({cell}) {{\n{pins}  }}\n}}\n"
    ))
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

fn built<'lib>(netlist: &Netlist<'lib>) -> R<TimingGraph<'lib>> {
    Ok(build(netlist)?)
}

fn fixture_graph<'lib>(
    name: &str,
    library: &'lib Library,
) -> R<(Netlist<'lib>, TimingGraph<'lib>)> {
    let netlist = linked(&fixture(name)?, library)?;
    let graph = built(&netlist)?;
    Ok((netlist, graph))
}

/// The vertex called `name` in the netlist's spelling: the port, or
/// `instance.pin`.
fn vertex_of(netlist: &Netlist<'_>, graph: &TimingGraph<'_>, name: &str) -> VertexId {
    graph
        .vertices
        .iter()
        .enumerate()
        .find(|(_, vertex)| netlist.name(vertex.terminal) == name)
        .map(|(v, _)| VertexId(v))
        .unwrap_or_else(|| panic!("no vertex {name:?}"))
}

/// How `v` is named: the port, or `instance.pin`.
fn vertex_name(netlist: &Netlist<'_>, graph: &TimingGraph<'_>, v: VertexId) -> String {
    netlist.name(graph.vertices[v.0].terminal)
}

fn names(
    netlist: &Netlist<'_>,
    graph: &TimingGraph<'_>,
    vertices: impl IntoIterator<Item = VertexId>,
) -> Vec<String> {
    vertices
        .into_iter()
        .map(|v| vertex_name(netlist, graph, v))
        .collect()
}

fn all_vertices(graph: &TimingGraph<'_>) -> Vec<VertexId> {
    (0..graph.vertices.len()).map(VertexId).collect()
}

/// The start points or the end points of `graph`, in its order.
fn points(netlist: &Netlist<'_>, graph: &TimingGraph<'_>, start: bool) -> Vec<String> {
    graph
        .vertices
        .iter()
        .filter(|vertex| {
            if start {
                vertex.is_start_point()
            } else {
                vertex.is_end_point()
            }
        })
        .map(|vertex| netlist.name(vertex.terminal))
        .collect()
}

fn sense_name(sense: Option<TimingSense>) -> &'static str {
    match sense {
        Some(TimingSense::PositiveUnate) => "positive_unate",
        Some(TimingSense::NegativeUnate) => "negative_unate",
        Some(TimingSense::NonUnate) => "non_unate",
        None => "none",
    }
}

fn type_name(timing_type: Option<TimingType>) -> &'static str {
    match timing_type {
        None => "none",
        Some(TimingType::Combinational) => "combinational",
        Some(TimingType::RisingEdge) => "rising_edge",
        Some(TimingType::SetupRising) => "setup_rising",
        Some(TimingType::HoldRising) => "hold_rising",
        Some(TimingType::RecoveryRising) => "recovery_rising",
        Some(TimingType::RemovalFalling) => "removal_falling",
        Some(TimingType::Clear) => "clear",
        Some(TimingType::Preset) => "preset",
        Some(_) => "other",
    }
}

/// How an edge is made: `net`, or the sense and type of its arc.
fn kind(kind: &EdgeKind<'_>) -> String {
    match kind {
        EdgeKind::Net(_) => NET.to_owned(),
        EdgeKind::Arc { sense, arc } => {
            format!("{} {}", sense_name(*sense), type_name(arc.timing_type))
        }
    }
}

/// The edges of `graph` as `from -> to: kind`, sorted.
fn edge_list(netlist: &Netlist<'_>, graph: &TimingGraph<'_>) -> Vec<String> {
    let mut list: Vec<String> = graph
        .edges
        .iter()
        .map(|edge| {
            format!(
                "{} -> {}: {}",
                vertex_name(netlist, graph, edge.from),
                vertex_name(netlist, graph, edge.to),
                kind(&edge.kind)
            )
        })
        .collect();
    list.sort();
    list
}

/// The steps as the same strings.
fn expected(steps: &[Step]) -> Vec<String> {
    let mut list: Vec<String> = steps
        .iter()
        .map(|(from, to, kind)| format!("{from} -> {to}: {kind}"))
        .collect();
    list.sort();
    list
}

/// The one edge of `graph` that leads from `from` to `to`.
fn step<'a, 'lib>(
    netlist: &'a Netlist<'lib>,
    graph: &'a TimingGraph<'lib>,
    from: &str,
    to: &str,
) -> &'a Edge<'lib> {
    let from = vertex_of(netlist, graph, from);
    let to = vertex_of(netlist, graph, to);
    let leads: Vec<_> = graph.vertices[from.0]
        .fanout
        .iter()
        .map(|&e| &graph.edges[e.0])
        .filter(|edge| edge.to == to)
        .collect();
    assert_eq!(leads.len(), 1, "one edge {from:?} -> {to:?}");
    leads[0]
}

#[test]
fn fixtures_build_into_the_hand_counted_graphs() -> R<()> {
    let library = library(&stdcells()?)?;
    for (name, shape) in SHAPES {
        let (netlist, graph) = fixture_graph(name, &library)?;
        let vertices: Vec<String> = names(&netlist, &graph, all_vertices(&graph));
        assert_eq!(vertices, shape.vertices, "{name}");

        let net_edges = graph
            .edges
            .iter()
            .filter(|edge| matches!(edge.kind, EdgeKind::Net(_)))
            .count();
        assert_eq!(
            (
                graph.vertices.len(),
                net_edges,
                graph.edges.len() - net_edges
            ),
            shape.counted,
            "{name}: vertices, net edges, cell edges"
        );

        assert_eq!(edge_list(&netlist, &graph), expected(shape.edges), "{name}");

        for edge in &graph.edges {
            let EdgeKind::Arc { sense, arc } = edge.kind else {
                continue;
            };
            let Terminal::Pin { instance, pin } = graph.vertices[edge.to.0].terminal else {
                panic!("{name}: an arc leads to an instance pin");
            };
            let cell_pin = netlist.instances[instance].pins[pin].pin;
            assert!(
                cell_pin.timing.iter().any(|other| std::ptr::eq(other, arc)),
                "{name}"
            );
            assert_eq!(sense, arc.timing_sense, "{name}");
        }

        assert_eq!(points(&netlist, &graph, true), shape.start_points, "{name}");
        assert_eq!(points(&netlist, &graph, false), shape.end_points, "{name}");
    }
    Ok(())
}

#[test]
fn the_select_arc_is_non_unate_and_tied_inputs_give_distinct_edges() -> R<()> {
    let library = library(&stdcells()?)?;
    let (netlist, graph) = fixture_graph("comb_mux_adder", &library)?;

    let select = step(&netlist, &graph, "umux.S", "umux.Z");
    assert!(matches!(
        &select.kind,
        EdgeKind::Arc {
            sense: Some(TimingSense::NonUnate),
            arc
        } if arc.timing_type == Some(TimingType::Combinational)
    ));
    for data in ["umux.A", "umux.B"] {
        let arc = step(&netlist, &graph, data, "umux.Z");
        assert!(matches!(
            &arc.kind,
            EdgeKind::Arc {
                sense: Some(TimingSense::PositiveUnate),
                ..
            }
        ));
    }

    let driver = vertex_of(&netlist, &graph, "un1.ZN");
    let fanout: Vec<(String, bool)> = graph.vertices[driver.0]
        .fanout
        .iter()
        .map(|&e| {
            let edge = &graph.edges[e.0];
            (
                vertex_name(&netlist, &graph, edge.to),
                matches!(edge.kind, EdgeKind::Net(_)),
            )
        })
        .collect();
    assert_eq!(
        fanout,
        [
            ("up.B".to_owned(), true),
            ("uq.B".to_owned(), true),
            ("uc.A".to_owned(), true),
            ("uc.B".to_owned(), true),
        ],
        "n1 has one driver and four loads"
    );

    let n1 = NetId(
        netlist
            .nets
            .iter()
            .position(|net| net.name == "n1")
            .expect("the net"),
    );
    let zn = vertex_of(&netlist, &graph, "uc.ZN");
    for (input, other) in [("uc.A", "uc.B"), ("uc.B", "uc.A")] {
        let input = vertex_of(&netlist, &graph, input);
        let other = vertex_of(&netlist, &graph, other);
        let vertex = &graph.vertices[input.0];
        assert_eq!(vertex.fanin.len(), 1);
        let into = &graph.edges[vertex.fanin[0].0];
        assert_eq!((into.from, into.to), (driver, input));
        assert!(matches!(into.kind, EdgeKind::Net(net) if net == n1));
        assert_ne!(vertex.fanin[0], graph.vertices[other.0].fanout[0]);
        assert_eq!(vertex.fanout.len(), 1);
        let arc = &graph.edges[vertex.fanout[0].0];
        assert_eq!((arc.from, arc.to), (input, zn));
        assert!(matches!(
            &arc.kind,
            EdgeKind::Arc {
                sense: Some(TimingSense::NegativeUnate),
                ..
            }
        ));
        assert_ne!(vertex.fanout[0], graph.vertices[other.0].fanout[0]);
    }
    Ok(())
}

#[test]
fn a_flop_passes_its_clock_and_keeps_its_checks() -> R<()> {
    let library = library(&stdcells()?)?;
    let (netlist, graph) = fixture_graph("reg_to_reg", &library)?;

    let launch = step(&netlist, &graph, "ff1.CK", "ff1.Q");
    assert!(matches!(
        &launch.kind,
        EdgeKind::Arc {
            sense: Some(TimingSense::NonUnate),
            arc
        } if arc.timing_type == Some(TimingType::RisingEdge)
    ));

    for ff in ["ff1", "ff2"] {
        let d = vertex_of(&netlist, &graph, &format!("{ff}.D"));
        let q = vertex_of(&netlist, &graph, &format!("{ff}.Q"));
        assert!(
            graph.vertices[d.0].fanout.is_empty(),
            "{ff}: no propagation edge leaves D"
        );
        assert!(
            !graph
                .edges
                .iter()
                .any(|edge| edge.to == q && edge.from == d),
            "{ff}: no edge crosses from D to Q"
        );
    }

    let ck = vertex_of(&netlist, &graph, "ff2.CK");
    let d = vertex_of(&netlist, &graph, "ff2.D");
    let data = &graph.vertices[d.0];
    assert!(data.is_end_point(), "ff2.D is an end point");
    assert!(!data.is_start_point(), "ff2.D is not a start point");
    let checks: Vec<(TimingType, VertexId)> = data
        .checks
        .iter()
        .map(|check| (check.timing_type, check.related))
        .collect();
    assert_eq!(
        checks,
        [(TimingType::SetupRising, ck), (TimingType::HoldRising, ck)]
    );
    let pin = library.cell("DFF").unwrap().pin("D").unwrap();
    assert_eq!(data.checks.len(), pin.timing.len());
    for (check, arc) in data.checks.iter().zip(&pin.timing) {
        assert!(std::ptr::eq(check.arc, arc));
    }
    Ok(())
}

#[test]
fn every_vertex_sits_above_its_fan_in_and_the_order_is_stable() -> R<()> {
    let shared = library(&stdcells()?)?;
    for (name, shape) in SHAPES {
        let (netlist, graph) = fixture_graph(name, &shared)?;
        assert_eq!(shape.levels.len(), graph.vertices.len(), "{name}");
        for (vertex, level) in shape.levels {
            let found = graph.vertices[vertex_of(&netlist, &graph, vertex).0].level;
            assert_eq!(found, *level, "{name}: {vertex}");
        }

        for edge in &graph.edges {
            assert!(
                graph.vertices[edge.from.0].level < graph.vertices[edge.to.0].level,
                "{name}: {:?}",
                edge
            );
        }
        for vertex in &graph.vertices {
            let highest = vertex
                .fanin
                .iter()
                .map(|&e| graph.vertices[graph.edges[e.0].from.0].level)
                .max();
            assert_eq!(vertex.level, highest.map_or(0, |level| level + 1), "{name}");
        }

        let mut sorted = graph.order.clone();
        sorted.sort();
        assert!(sorted.into_iter().eq(all_vertices(&graph)), "{name}");
        assert!(
            graph
                .order
                .is_sorted_by_key(|&v| (graph.vertices[v.0].level, v)),
            "{name}"
        );
        let position = |v: VertexId| {
            graph
                .order
                .iter()
                .position(|&other| other == v)
                .expect("every vertex is in the order")
        };
        for edge in &graph.edges {
            assert!(position(edge.from) < position(edge.to), "{name}");
        }

        let reread = library(&stdcells()?)?;
        let (netlist_again, graph_again) = fixture_graph(name, &reread)?;
        assert_eq!(graph_again, graph, "{name}");
        assert_eq!(
            names(
                &netlist_again,
                &graph_again,
                graph_again.order.iter().copied()
            ),
            names(&netlist, &graph, graph.order.iter().copied()),
            "{name}"
        );
    }
    Ok(())
}

/// A cycle as the error names it: the pins, each as a `String`.
fn cycle(pins: &[&str]) -> Vec<String> {
    pins.iter().map(|pin| (*pin).to_owned()).collect()
}

#[test]
fn a_two_gate_loop_is_a_structured_error() -> R<()> {
    let library = library(&stdcells()?)?;
    let netlist = linked(LATCH, &library)?;
    let error = build(&netlist).expect_err("the latch has a loop");
    assert_eq!(
        error,
        GraphError::Loop {
            cycle: cycle(&["u1.B", "u1.ZN", "u2.B", "u2.ZN"])
        }
    );
    assert_eq!(
        error.to_string(),
        "loop in the timing graph -> u1.B -> u1.ZN -> u2.B -> u2.ZN -> u1.B"
    );
    let boxed: Box<dyn Error> = Box::new(error);
    assert!(boxed.source().is_none());
    Ok(())
}

#[test]
fn a_clock_fed_from_its_own_flop_is_a_loop_too() -> R<()> {
    let library = library(&stdcells()?)?;
    let fed_back = "module m (d, q);\n  input  d;\n  output q;\n  wire c;\n  DFF ff (.D(d), .CK(c), .Q(q));\n  BUF u1 (.A(q), .Z(c));\nendmodule\n";
    let netlist = linked(fed_back, &library)?;
    assert_eq!(
        build(&netlist),
        Err(GraphError::Loop {
            cycle: cycle(&["ff.CK", "ff.Q", "u1.A", "u1.Z"])
        })
    );
    Ok(())
}

#[test]
fn an_arc_without_a_timing_type_is_a_combinational_delay_arc() -> R<()> {
    let library = cell_library(
        "X",
        "    pin (A) { direction : input; }\n    pin (Z) { direction : output; timing () { related_pin : \"A\"; timing_sense : positive_unate; } }\n",
    )?;
    let netlist = linked(
        "module m (a, b);\n  input a;\n  output b;\n  X u1 (.A(a), .Z(b));\nendmodule\n",
        &library,
    )?;
    let graph = built(&netlist)?;
    assert_eq!(graph.edges.len(), 3);
    let arc = &graph.edges[2];
    assert!(matches!(
        &arc.kind,
        EdgeKind::Arc {
            sense: Some(TimingSense::PositiveUnate),
            arc
        } if arc.timing_type.is_none()
    ));
    Ok(())
}

/// `min_pulse_width` and `minimum_period` are no edge and no check of the
/// graph either; the analysis reads them from the cell (`tests/limits.rs`).
#[test]
fn timing_groups_the_graph_does_not_read_are_passed_over() -> R<()> {
    for group in [
        "timing () { related_pin : \"EN\"; timing_type : three_state_stable; }",
        "timing () { related_pin : \"EN\"; timing_type : non_unate; }",
        "timing () { related_pin : \"EN\"; timing_type : min_pulse_width; }",
        "timing () { timing_type : minimum_period; }",
    ] {
        let library = cell_library(
            "X",
            &format!(
                "    pin (EN) {{ direction : input; }}\n    pin (Z) {{ direction : output; {group} }}\n"
            ),
        )?;
        let netlist = linked(
            "module m (a, b);\n  input a;\n  output b;\n  X u1 (.EN(a), .Z(b));\nendmodule\n",
            &library,
        )?;
        let graph = built(&netlist)?;
        assert_eq!(
            edge_list(&netlist, &graph),
            ["a -> u1.EN: net", "u1.Z -> b: net"],
            "{group:?}"
        );
        let z = vertex_of(&netlist, &graph, "u1.Z");
        let en = vertex_of(&netlist, &graph, "u1.EN");
        assert!(graph.vertices[z.0].fanin.is_empty() && graph.vertices[z.0].level == 0);
        assert!(
            graph.vertices[en.0].level == 1
                && !graph.vertices[en.0].clock
                && !graph.vertices[z.0].is_end_point()
                && !graph.vertices[z.0].is_start_point(),
            "{group:?}"
        );
    }
    Ok(())
}

#[test]
fn three_state_controls_take_their_sense_from_the_high_impedance_condition() -> R<()> {
    use TimingSense::{NegativeUnate, NonUnate, PositiveUnate};
    let module = one_module(
        "module m (a, en, y); input a, en; output y; X u (.A(a), .EN(en), .Y(y)); endmodule",
    )?;
    let cells = |condition: &str| -> R<Library> {
        cell_library(
            "X",
            &format!(
                r#"
          pin (A) {{ direction : input; }}
          pin (EN) {{ direction : input; }}
          pin (Y) {{
            direction : output;
            {condition}
            timing () {{ related_pin : "EN"; timing_type : three_state_enable; }}
            timing () {{ related_pin : "EN"; timing_type : three_state_disable; }}
          }}
        "#
            ),
        )
    };
    for (condition, expected) in [
        ("EN & A", vec![NegativeUnate, PositiveUnate]),
        ("!(EN | A)", vec![PositiveUnate, NegativeUnate]),
        ("EN ^ A", vec![NonUnate, NonUnate]),
        ("A", vec![]),
    ] {
        let library = cells(&format!(r#"three_state : "{condition}";"#))?;
        let netlist = link(&module, &library)?;
        let graph = built(&netlist)?;
        let controls: Vec<_> = graph
            .edges
            .iter()
            .filter_map(|edge| match edge.kind {
                EdgeKind::Arc { sense, .. } => Some(sense.expect("inferred control sense")),
                EdgeKind::Net(_) => None,
            })
            .collect();
        assert_eq!(controls, expected, "{condition}");
    }

    // Non-unate can be inferred at one corner and implicit at the next.
    let inferred = cells(r#"three_state : "EN ^ A";"#)?;
    let implicit = cells("")?;
    let mut corner = CornerGraph::build(link(&module, &inferred)?, GraphOptions::default())?;
    for lib in [&implicit, &inferred] {
        corner.rebind(link(&module, lib)?)?;
        assert_eq!(corner.graph(), &build(corner.netlist())?);
    }
    Ok(())
}

#[test]
fn clear_and_preset_arcs_are_edges_from_their_pin_to_the_output() -> R<()> {
    // An active-low reset clears Q and an active-low set presets it. The
    // arc joins the pin to the output whatever sense it states, and the
    // graph keeps the sense: the propagation decides which edges it carries.
    for (timing_type, sense) in [
        ("clear", "positive_unate"),
        ("clear", "negative_unate"),
        ("clear", "non_unate"),
        ("preset", "positive_unate"),
        ("preset", "negative_unate"),
    ] {
        let library = cell_library(
            "X",
            &format!(
                "    pin (CK) {{ direction : input; }}\n    pin (RN) {{ direction : input; }}\n    pin (SN) {{ direction : input; }}\n    pin (Q) {{\n      direction : output;\n      timing () {{ related_pin : \"CK\"; timing_type : rising_edge; timing_sense : non_unate; }}\n      timing () {{ related_pin : \"RN\"; timing_type : clear; timing_sense : positive_unate; }}\n      timing () {{ related_pin : \"SN\"; timing_type : preset; timing_sense : positive_unate; }}\n      timing () {{ related_pin : \"SN\"; timing_type : {timing_type}; timing_sense : {sense}; }}\n    }}\n"
            ),
        )?;
        let netlist = linked(
            "module m (c, r, s, q);\n  input  c, r, s;\n  output q;\n  X u1 (.CK(c), .RN(r), .SN(s), .Q(q));\nendmodule\n",
            &library,
        )?;
        let graph = built(&netlist)?;
        let mut edges = edge_list(&netlist, &graph);
        edges.retain(|edge| edge.contains("u1.SN -> u1.Q") || edge.contains("u1.RN -> u1.Q"));
        assert_eq!(
            edges,
            [
                "u1.RN -> u1.Q: positive_unate clear".to_owned(),
                format!("u1.SN -> u1.Q: {sense} {timing_type}"),
                "u1.SN -> u1.Q: positive_unate preset".to_owned(),
            ],
            "{timing_type} {sense}"
        );
        // Neither pin is a clock, and the arc makes Q neither a start nor an
        // end point: the checks of the pins are what end paths there.
        let (rn, q) = (
            vertex_of(&netlist, &graph, "u1.RN"),
            vertex_of(&netlist, &graph, "u1.Q"),
        );
        assert!(!graph.vertices[rn.0].clock && !graph.vertices[rn.0].is_start_point());
        assert!(!graph.vertices[q.0].is_end_point());
        // The output sits above both pins.
        let sn = vertex_of(&netlist, &graph, "u1.SN");
        assert!(graph.vertices[q.0].level > graph.vertices[rn.0].level);
        assert!(graph.vertices[q.0].level > graph.vertices[sn.0].level);
    }
    Ok(())
}

#[test]
fn a_clear_or_preset_arc_the_options_leave_out_is_passed_over() -> R<()> {
    let library = cell_library(
        "X",
        concat!(
            "    pin (CK) { direction : input; }\n",
            "    pin (RN) { direction : input; }\n",
            "    pin (Q) {\n",
            "      direction : output;\n",
            "      timing () { related_pin : \"CK\"; timing_type : rising_edge; timing_sense : non_unate; }\n",
            "      timing () { related_pin : \"RN\"; timing_type : clear; timing_sense : positive_unate; }\n",
            "    }\n",
        ),
    )?;
    let netlist = linked(
        "module m (c, r, q);\n  input  c, r;\n  output q;\n  X u1 (.CK(c), .RN(r), .Q(q));\nendmodule\n",
        &library,
    )?;
    // Default options: the arc is an edge.
    assert_eq!(
        edge_list(&netlist, &built(&netlist)?),
        [
            "c -> u1.CK: net",
            "r -> u1.RN: net",
            "u1.CK -> u1.Q: non_unate rising_edge",
            "u1.Q -> q: net",
            "u1.RN -> u1.Q: positive_unate clear",
        ]
    );
    let graph = build_with(
        &netlist,
        &GraphOptions {
            clear_preset_arcs: false,
        },
    )?;
    assert_eq!(
        edge_list(&netlist, &graph),
        [
            "c -> u1.CK: net",
            "r -> u1.RN: net",
            "u1.CK -> u1.Q: non_unate rising_edge",
            "u1.Q -> q: net",
        ]
    );
    let rn = vertex_of(&netlist, &graph, "u1.RN");
    assert!(graph.vertices[rn.0].fanout.is_empty());
    Ok(())
}

/// A flip-flop with an asynchronous reset: `CLK -> Q`, and a recovery and a
/// removal check on `RN` against `CLK`.
fn flop_with_reset() -> R<Library> {
    cell_library(
        "X",
        concat!(
            "    pin (CLK) { direction : input; }\n",
            "    pin (RN) { direction : input;\n",
            "      timing () { related_pin : \"CLK\"; timing_type : recovery_rising; }\n",
            "      timing () { related_pin : \"CLK\"; timing_type : removal_falling; }\n",
            "    }\n",
            "    pin (Q) { direction : output; timing () { related_pin : \"CLK\"; timing_type : rising_edge; timing_sense : non_unate; } }\n",
        ),
    )
}

#[test]
fn recovery_and_removal_arcs_are_checks() -> R<()> {
    let library = flop_with_reset()?;
    let netlist = linked(
        "module m (c, r, q);\n  input  c, r;\n  output q;\n  X u1 (.CLK(c), .RN(r), .Q(q));\nendmodule\n",
        &library,
    )?;
    let graph = built(&netlist)?;
    let clk = vertex_of(&netlist, &graph, "u1.CLK");
    let rn = vertex_of(&netlist, &graph, "u1.RN");
    let reset = &graph.vertices[rn.0];
    assert!(reset.is_end_point() && !reset.is_start_point());
    let checks: Vec<(TimingType, VertexId)> = reset
        .checks
        .iter()
        .map(|check| (check.timing_type, check.related))
        .collect();
    assert_eq!(
        checks,
        [
            (TimingType::RecoveryRising, clk),
            (TimingType::RemovalFalling, clk)
        ]
    );
    assert!(graph.vertices[clk.0].clock && graph.vertices[clk.0].is_start_point());
    Ok(())
}

#[test]
fn a_clock_pin_stays_one_whatever_the_instance_connects() -> R<()> {
    let library = flop_with_reset()?;
    for (src, unconnected) in [
        (
            "module m (c, r);\n  input c, r;\n  X u1 (.CLK(c), .RN(r));\nendmodule\n",
            &["u1.Q"][..],
        ),
        (
            "module m (c, q);\n  input c;\n  output q;\n  X u1 (.CLK(c), .Q(q));\nendmodule\n",
            &["u1.RN"][..],
        ),
        (
            "module m (c);\n  input c;\n  X u1 (.CLK(c));\nendmodule\n",
            &["u1.Q", "u1.RN"][..],
        ),
    ] {
        let netlist = linked(src, &library)?;
        let graph = built(&netlist)?;
        let clk = vertex_of(&netlist, &graph, "u1.CLK");
        assert!(
            graph.vertices[clk.0].clock && graph.vertices[clk.0].is_start_point(),
            "{unconnected:?}"
        );
        assert!(
            graph
                .vertices
                .iter()
                .all(|vertex| !unconnected.contains(&netlist.name(vertex.terminal).as_str())),
            "{unconnected:?}"
        );
    }
    Ok(())
}

#[test]
fn an_arc_whose_related_pin_is_not_in_the_cell_is_an_error() -> R<()> {
    let missing = cell_library(
        "X",
        "    pin (Z) { direction : output; timing () { timing_type : combinational; } }\n    pin (CK) { direction : input; }\n",
    )?;
    let unknown = cell_library(
        "X",
        "    pin (Z) { direction : output; timing () { related_pin : \"CKK\"; timing_type : rising_edge; } }\n    pin (CK) { direction : input; }\n",
    )?;
    for (library, error, shown) in [
        (
            missing,
            GraphError::NoRelatedPin {
                cell: "X".to_owned(),
                pin: "Z".to_owned(),
            },
            "arc on pin \"Z\" of cell \"X\" names no related pin",
        ),
        (
            unknown,
            GraphError::UnknownRelatedPin {
                cell: "X".to_owned(),
                pin: "Z".to_owned(),
                related_pin: "CKK".to_owned(),
            },
            "arc on pin \"Z\" of cell \"X\" names related pin \"CKK\", which the cell does not have",
        ),
    ] {
        for src in [
            "module m (c);\n  input c;\n  X u1 (.CK(c));\nendmodule\n",
            "module m (c, q);\n  input c;\n  output q;\n  X u1 (.CK(c), .Z(q));\nendmodule\n",
        ] {
            let netlist = linked(src, &library)?;
            let found = build(&netlist).expect_err("the arc cannot be resolved");
            assert_eq!(found, error);
            assert_eq!(found.to_string(), shown);
        }
    }
    Ok(())
}

#[test]
fn pins_the_instance_does_not_connect_have_no_vertex_and_open_pins_do() -> R<()> {
    let library = cell_library(
        "X",
        "    pin (A) { direction : input; }\n    pin (B) { direction : input; }\n    pin (Z) { direction : output; timing () { related_pin : \"A\"; timing_type : combinational; } timing () { related_pin : \"B\"; timing_type : combinational; } }\n",
    )?;
    let netlist = linked(
        "module m (a, b);\n  input a;\n  output b;\n  wire n;\n  X u1 (.A(a), .Z(b));\n  X u2 (.A(), .Z(n));\nendmodule\n",
        &library,
    )?;
    let graph = built(&netlist)?;
    let vertices: Vec<String> = names(&netlist, &graph, all_vertices(&graph));
    assert_eq!(vertices, ["a", "b", "u1.A", "u1.Z", "u2.A", "u2.Z"]);
    assert_eq!(
        edge_list(&netlist, &graph),
        [
            "a -> u1.A: net",
            "u1.A -> u1.Z: none combinational",
            "u1.Z -> b: net",
            "u2.A -> u2.Z: none combinational"
        ]
    );
    let open = vertex_of(&netlist, &graph, "u2.A");
    assert!(graph.vertices[open.0].fanin.is_empty() && graph.vertices[open.0].level == 0);
    Ok(())
}

#[test]
fn an_inout_port_does_not_drive_itself() -> R<()> {
    let library = library(&stdcells()?)?;
    let netlist = linked(
        "module m (a, b);\n  inout  a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n",
        &library,
    )?;
    let port = Terminal::Port(NetId(0));
    let a = netlist.net("a").expect("the net");
    assert_eq!(a.driver, Some(port));
    assert!(a.loads.contains(&port));

    let graph = built(&netlist)?;
    assert_eq!(
        edge_list(&netlist, &graph),
        [
            "a -> u1.A: net",
            "u1.A -> u1.ZN: negative_unate combinational",
            "u1.ZN -> b: net",
        ]
    );
    let a = vertex_of(&netlist, &graph, "a");
    let vertex = &graph.vertices[a.0];
    assert!(vertex.is_port() && vertex.is_start_point() && vertex.is_end_point());
    assert_eq!(vertex.level, 0);
    Ok(())
}

/// The cells a random netlist is built from: the cell, its input pins and its
/// output pin.
const CELLS: [(&str, &[&str], &str); 5] = [
    ("INV", &["A"], "ZN"),
    ("BUF", &["A"], "Z"),
    ("NAND2", &["A", "B"], "ZN"),
    ("MUX2", &["A", "B", "S"], "Z"),
    ("DFF", &["D", "CK"], "Q"),
];

/// A small deterministic generator, so the random netlists are the same on
/// every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// Whether a throw of `n` sides comes up.
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

/// A netlist of the fixture cells with input ports, output ports and wires:
/// every input pin is tied to an input port or a wire, and every output pin
/// drives a wire or an output port of its own, or nothing. Feedback is free,
/// so some of these netlists loop and some do not.
fn random_netlist(random: &mut Lcg) -> String {
    let inputs = 1 + random.below(3);
    let outputs = random.below(3);
    let wires = random.below(6);
    let count = 1 + random.below(10);
    let names = |(first, n): (char, usize)| {
        (0..n)
            .map(|k| format!("{first}{k}"))
            .collect::<Vec<String>>()
    };
    let mut ports = names(('i', inputs));
    ports.extend(names(('o', outputs)));
    let mut src = format!("module m ({});\n", ports.join(", "));
    src.push_str(&format!("  input {};\n", names(('i', inputs)).join(", ")));
    if outputs > 0 {
        src.push_str(&format!("  output {};\n", names(('o', outputs)).join(", ")));
    }
    if wires > 0 {
        src.push_str(&format!("  wire {};\n", names(('w', wires)).join(", ")));
    }
    let mut drivers = names(('i', inputs));
    drivers.extend(names(('w', wires)));
    let mut sinks = names(('w', wires));
    sinks.extend(names(('o', outputs)));
    for u in 0..count {
        let (cell, pins, output) = CELLS[random.below(CELLS.len())];
        let mut connections: Vec<String> = pins
            .iter()
            .map(|pin| {
                if random.one_in(8) {
                    format!(".{pin}()")
                } else {
                    let net = &drivers[random.below(drivers.len())];
                    format!(".{pin}({net})")
                }
            })
            .collect();
        let sink = if sinks.is_empty() || random.one_in(5) {
            None
        } else {
            Some(sinks.swap_remove(random.below(sinks.len())))
        };
        connections.push(match sink {
            Some(net) => format!(".{output}({net})"),
            None => format!(".{output}()"),
        });
        src.push_str(&format!("  {cell} u{u} ({});\n", connections.join(", ")));
    }
    src.push_str("endmodule\n");
    src
}

/// The propagation edges of `netlist`, as the names of where each starts and
/// ends, read off the net bits and the library's arc types.
fn described_edges(netlist: &Netlist<'_>) -> Vec<(String, String)> {
    let mut edges = Vec::new();
    for bit in &netlist.nets {
        if let Some(driver) = bit.driver {
            for load in &bit.loads {
                if *load != driver {
                    edges.push((netlist.name(driver), netlist.name(*load)));
                }
            }
        }
    }
    for instance in &netlist.instances {
        for pin in &instance.pins {
            for arc in &pin.pin.timing {
                let delay = matches!(
                    arc.timing_type,
                    None | Some(TimingType::Combinational)
                        | Some(TimingType::RisingEdge)
                        | Some(TimingType::FallingEdge)
                );
                if !delay {
                    continue;
                }
                let related = arc.related_pin.as_deref().and_then(|related| {
                    instance.pins.iter().find(|other| other.pin.name == related)
                });
                if let Some(related) = related {
                    edges.push((
                        format!("{}.{}", instance.name, related.pin.name),
                        format!("{}.{}", instance.name, pin.pin.name),
                    ));
                }
            }
        }
    }
    edges
}

#[test]
fn random_netlists_levelize_or_report_a_loop_without_panicking() -> R<()> {
    let library = library(&stdcells()?)?;
    let mut random = Lcg(0x5eed);
    let (mut levelized, mut looped) = (0, 0);
    for _ in 0..2000 {
        let netlist = linked(&random_netlist(&mut random), &library)?;
        match build(&netlist) {
            Ok(graph) => {
                levelized += 1;
                assert_eq!(graph.order.len(), graph.vertices.len());
                assert!(graph
                    .order
                    .is_sorted_by_key(|&v| (graph.vertices[v.0].level, v)));
                let position = |v: VertexId| graph.order.iter().position(|&other| other == v);
                for (e, edge) in graph.edges.iter().enumerate() {
                    let id = EdgeId(e);
                    assert!(
                        graph.vertices[edge.from.0].fanout.contains(&id)
                            && graph.vertices[edge.to.0].fanin.contains(&id)
                    );
                    assert!(graph.vertices[edge.from.0].level < graph.vertices[edge.to.0].level);
                    assert!(position(edge.from) < position(edge.to));
                }
                for vertex in &graph.vertices {
                    let highest = vertex
                        .fanin
                        .iter()
                        .map(|&e| graph.vertices[graph.edges[e.0].from.0].level)
                        .max();
                    assert_eq!(vertex.level, highest.map_or(0, |level| level + 1));
                }
                let net_edges: usize = netlist
                    .nets
                    .iter()
                    .filter_map(|bit| {
                        bit.driver
                            .map(|driver| bit.loads.iter().filter(|load| **load != driver).count())
                    })
                    .sum();
                assert_eq!(
                    graph
                        .edges
                        .iter()
                        .filter(|edge| matches!(edge.kind, EdgeKind::Net(_)))
                        .count(),
                    net_edges
                );
            }
            Err(GraphError::Loop { cycle }) => {
                looped += 1;
                let mut distinct = cycle.clone();
                distinct.sort();
                distinct.dedup();
                assert_eq!(distinct.len(), cycle.len(), "{cycle:?}");
                let edges = described_edges(&netlist);
                for (from, to) in cycle.iter().zip(cycle.iter().cycle().skip(1)) {
                    assert!(edges.contains(&(from.clone(), to.clone())), "{cycle:?}");
                }
            }
            Err(error) => panic!("{error}"),
        }
    }
    assert!(
        levelized > 0 && looped > 0,
        "{levelized} levelized, {looped} looped"
    );
    Ok(())
}

#[test]
fn assignments_carry_one_driver_to_the_loads_of_every_name() -> R<()> {
    let library = library(&stdcells()?)?;
    // `a` is aliased to the output port `b`; `n1` to `n2`, which the second
    // inverter loads; and `half` to two output ports, each its own endpoint.
    let src = "module m (input wire a, output wire b, output wire y1, output wire y2);\n  wire n1, n2, half;\n  INV u1 (.A(a), .ZN(n1));\n  INV u2 (.A(n2), .ZN(half));\n  assign n2 = n1;\n  assign b = a;\n  assign y1 = half, y2 = half;\nendmodule\n";
    let netlist = linked(src, &library)?;
    let graph = built(&netlist)?;
    assert_eq!(
        names(&netlist, &graph, all_vertices(&graph)),
        ["a", "b", "y1", "y2", "u1.A", "u1.ZN", "u2.A", "u2.ZN"]
    );
    assert_eq!(
        edge_list(&netlist, &graph),
        expected(&[
            ("a", "u1.A", NET),
            ("u1.A", "u1.ZN", NEGATIVE),
            ("u1.ZN", "u2.A", NET),
            ("u2.A", "u2.ZN", NEGATIVE),
            ("u2.ZN", "y1", NET),
            ("u2.ZN", "y2", NET),
            ("a", "b", NET),
        ]),
        "one edge per driver and load, whichever name the load is tied to"
    );
    assert_eq!(points(&netlist, &graph, true), ["a"]);
    assert_eq!(points(&netlist, &graph, false), ["b", "y1", "y2"]);
    assert_eq!(
        points_of_level(&netlist, &graph, 5),
        ["y1", "y2"],
        "the two aliased outputs sit at the same level"
    );
    // The edge into b is the net bit b, whose driver is the port a; the
    // edge into u2.A is the net bit n2, driven by u1.ZN through n1.
    for (from, to, spelling) in [
        ("a", "b", "b"),
        ("u1.ZN", "u2.A", "n2"),
        ("u2.ZN", "y2", "y2"),
    ] {
        let edge = step(&netlist, &graph, from, to);
        let EdgeKind::Net(net) = edge.kind else {
            panic!("{from} -> {to} is a net edge")
        };
        let net = netlist.nets[net.0].name.as_str();
        assert_eq!(net, spelling, "the edge is the net bit the load is tied to");
        assert_eq!(
            netlist.name(netlist.net(net).expect("the bit").driver.expect("a driver")),
            from
        );
    }
    Ok(())
}

/// The vertices at `level`, in the graph's order.
fn points_of_level(netlist: &Netlist<'_>, graph: &TimingGraph<'_>, level: usize) -> Vec<String> {
    names(
        netlist,
        graph,
        graph
            .order
            .iter()
            .copied()
            .filter(|&v| graph.vertices[v.0].level == level),
    )
}

#[test]
fn a_pin_tied_to_a_constant_is_an_endpoint_nothing_reaches() -> R<()> {
    let library = library(&stdcells()?)?;
    let src = "module top (input wire ck, input wire rst_n, output wire q);\n  DFFRN ff (.CK(ck), .D(1'h1), .Q(q), .RN(rst_n));\nendmodule\n";
    let netlist = linked(src, &library)?;
    let graph = built(&netlist)?;
    assert_eq!(
        names(&netlist, &graph, all_vertices(&graph)),
        ["ck", "rst_n", "q", "ff.CK", "ff.D", "ff.Q", "ff.RN"]
    );
    assert_eq!(
        edge_list(&netlist, &graph),
        expected(&[
            ("ck", "ff.CK", NET),
            ("rst_n", "ff.RN", NET),
            ("ff.Q", "q", NET),
            ("ff.CK", "ff.Q", EDGE),
            ("ff.RN", "ff.Q", "positive_unate clear"),
        ]),
        "no edge leads to or from the pin tied to the constant"
    );
    let d = vertex_of(&netlist, &graph, "ff.D");
    let vertex = &graph.vertices[d.0];
    assert!(vertex.fanin.is_empty() && vertex.fanout.is_empty());
    assert_eq!(vertex.checks.len(), 2, "setup and hold stay on the pin");
    assert!(!vertex.is_start_point() && vertex.is_end_point());
    assert_eq!(points(&netlist, &graph, true), ["ck", "rst_n", "ff.CK"]);
    assert_eq!(points(&netlist, &graph, false), ["q", "ff.D", "ff.RN"]);
    assert_eq!(vertex.level, 0, "like any vertex no edge leads to");
    assert_eq!(
        graph
            .order
            .iter()
            .filter(|&&v| graph.vertices[v.0].level == 0)
            .count(),
        3,
        "ck, rst_n and ff.D"
    );
    Ok(())
}
