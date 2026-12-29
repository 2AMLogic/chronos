//! Linking a design of several modules: `chronos::netlist::link_design`, and
//! the SDC and SPEF names of the flattened netlist.

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, link_design, parse, LinkError, Netlist, Terminal};
use chronos::pnr_guidance::{guidance, Limit, LimitSource};
use chronos::sdc;
use chronos::spef;
use chronos::sta::{self, TimingConstraints};

fn library() -> Library {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../fixtures/chronos_test_stdcells.lib"
    );
    let source = std::fs::read_to_string(path).unwrap();
    Library::from_ast(&parse_library(&source).unwrap()).unwrap()
}

fn linked<'l>(source: &str, top: Option<&str>, library: &'l Library) -> Netlist<'l> {
    link_design(&parse(source).unwrap(), top, library).unwrap()
}

fn error(source: &str, top: Option<&str>) -> LinkError {
    let library = library();
    let error = link_design(&parse(source).unwrap(), top, &library)
        .map(|netlist| netlist.module)
        .unwrap_err();
    // Every error is at a place and reads as a diagnostic.
    assert!(error
        .to_string()
        .starts_with(&error.span().start.to_string()));
    error
}

/// The names on the wire of net bit `name`.
fn wire<'n>(netlist: &'n Netlist<'_>, name: &str) -> Vec<&'n str> {
    let id = netlist.net_id(name).unwrap_or_else(|| panic!("{name}"));
    netlist
        .aliases(id)
        .iter()
        .map(|&net| netlist.nets[net.0].name.as_str())
        .collect()
}

fn driver(netlist: &Netlist<'_>, name: &str) -> Option<String> {
    let net = netlist.net(name).unwrap_or_else(|| panic!("{name}"));
    net.driver.map(|terminal| netlist.report_name(terminal))
}

/// Every load of the wire of net bit `name`.
fn loads(netlist: &Netlist<'_>, name: &str) -> Vec<String> {
    let id = netlist.net_id(name).unwrap_or_else(|| panic!("{name}"));
    let mut loads: Vec<String> = netlist
        .aliases(id)
        .iter()
        .flat_map(|net| &netlist.nets[net.0].loads)
        .map(|&load| netlist.report_name(load))
        .collect();
    loads.sort();
    loads
}

const NESTED: &str = "\
module leaf (a, b, y, z, open_in, open_out);
  input a; input [1:0] b; output y; output [1:0] z; input open_in; output open_out;
  wire [3:0] w;
  NAND2 u_leaf (.A(a), .B(b[1]), .ZN(w[3]));
  BUF u_open (.A(open_in), .Z(open_out));
  assign y = w[3];
  assign z = {b[0], b[1]};
endmodule
module mid (i, o, p);
  input [2:0] i; output [1:0] o; output p;
  leaf u_leaf0 (.a(i[2]), .b(i[1:0]), .y(p), .z(o), .open_in());
endmodule
module top (x, t, q, r);
  input [1:0] x; input t; output [1:0] q; output r;
  wire n, m;
  mid u_sub (.i({x[1], t, 1'b1}), .o(q), .p(n));
  assign m = n;
  BUF last (.A(m), .Z(r));
endmodule
";

#[test]
fn a_hierarchy_has_paths_drivers_loads_and_aliases() {
    let library = library();
    let netlist = linked(NESTED, None, &library);
    assert_eq!(netlist.module, "top");
    let instances: Vec<&str> = netlist.instances.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        instances,
        ["u_sub/u_leaf0/u_leaf", "u_sub/u_leaf0/u_open", "last"]
    );

    // A scalar port through two levels, and a concatenation on a child port.
    assert_eq!(
        wire(&netlist, "x[1]"),
        ["x[1]", "u_sub/i[2]", "u_sub/u_leaf0/a"]
    );
    assert_eq!(driver(&netlist, "u_sub/u_leaf0/a").unwrap(), "x[1]");
    assert_eq!(loads(&netlist, "x[1]"), ["u_sub/u_leaf0/u_leaf/A"]);
    // A part select on a child port.
    assert_eq!(
        wire(&netlist, "t"),
        [
            "t",
            "q[0]",
            "u_sub/i[1]",
            "u_sub/o[0]",
            "u_sub/u_leaf0/b[1]",
            "u_sub/u_leaf0/z[0]"
        ]
    );
    assert_eq!(loads(&netlist, "t"), ["q[0]", "u_sub/u_leaf0/u_leaf/B"]);
    // A constant tied to a child port reaches the output it feeds through.
    let tied = netlist.net("q[1]").unwrap();
    assert_eq!(tied.driver, None);
    assert_eq!(tied.constant.map(|c| c.value), Some(1));
    // An internal bus bit, and an assignment across two boundaries.
    assert_eq!(
        driver(&netlist, "u_sub/u_leaf0/w[3]").unwrap(),
        "u_sub/u_leaf0/u_leaf/ZN"
    );
    assert_eq!(
        wire(&netlist, "n"),
        ["n", "m", "u_sub/p", "u_sub/u_leaf0/y", "u_sub/u_leaf0/w[3]"]
    );
    assert_eq!(loads(&netlist, "n"), ["last/A"]);
    // Ports left open, by `.P()` and by not being named.
    assert_eq!(driver(&netlist, "u_sub/u_leaf0/open_in"), None);
    assert_eq!(wire(&netlist, "u_sub/u_leaf0/open_out").len(), 1);
    // Ports of module instances are no ports of the design.
    assert!(netlist.net("u_sub/i[2]").unwrap().port.is_none());
    assert_eq!(
        netlist
            .nets
            .iter()
            .filter(|net| matches!(net.driver, Some(Terminal::Port(_))) && net.port.is_some())
            .count(),
        4
    );
}

#[test]
fn one_module_links_as_link_has_it() {
    let library = library();
    let source = "module top (a, b);\n input a; output b; wire \\n/1 ;\n \
                  INV \\u/1 (.A(a), .ZN(\\n/1 ));\n INV u2 (.A(\\n/1 ), .ZN(b));\nendmodule\n";
    let design = parse(source).unwrap();
    assert_eq!(
        link_design(&design, None, &library).unwrap(),
        link(&design.modules[0], &library).unwrap()
    );
}

#[test]
fn a_library_cell_wins_over_a_module_of_its_name() {
    let library = library();
    let source = "module INV (A, ZN);\n input A; output ZN;\n BUF b (.A(A), .Z(ZN));\nendmodule\n\
                  module top (a, z);\n input a; output z;\n INV u (.A(a), .ZN(z));\nendmodule\n";
    let netlist = linked(source, None, &library);
    assert_eq!(netlist.module, "top");
    assert_eq!(netlist.instances.len(), 1);
    assert_eq!(netlist.instances[0].cell.name, "INV");
}

const PAIR: &str = "module sub (i, o);\n input [1:0] i; output o;\n \
                    NAND2 u (.A(i[0]), .B(i[1]), .ZN(o));\nendmodule\n";

fn top(body: &str) -> String {
    format!("{PAIR}module top (a, z);\n input a; output z; wire [1:0] w;\n {body}\nendmodule\n")
}

#[test]
fn bad_connections_are_errors() {
    assert!(matches!(
        error(&top("sub s (.nope(a));"), None),
        LinkError::UnknownPort { port, .. } if port == "nope"
    ));
    for connection in [".i(a)", ".i({a, a, a})", ".i({w, a})", ".o(w)"] {
        assert!(
            matches!(
                error(&top(&format!("sub s ({connection});")), None),
                LinkError::PortWidthMismatch { .. }
            ),
            "{connection}"
        );
    }
    assert!(matches!(
        error(&top("sub s (.o(z), .o(z));"), None),
        LinkError::DuplicatePin { .. }
    ));
    assert!(matches!(
        error(&top("sub s (.o(1'b0));"), None),
        LinkError::ConstantOutput { .. }
    ));
    // Two module instances drive one net; a module drives its input port
    // against the parent.
    assert!(matches!(
        error(&top("sub s (.o(z)), t (.o(z));"), None),
        LinkError::MultipleDrivers { .. }
    ));
    let driven = "module d (i);\n input i; BUF b (.A(i), .Z(i));\nendmodule\n\
                  module top (a);\n input a; d u (.i(a));\nendmodule\n";
    assert!(matches!(
        error(driven, None),
        LinkError::MultipleDrivers { .. }
    ));
    assert!(matches!(
        error(&top("missing s ();"), Some("top")),
        LinkError::UnknownCell { .. }
    ));
}

#[test]
fn the_top_must_be_one_known_module() {
    assert!(matches!(
        error(PAIR, Some("nope")),
        LinkError::UnknownTop { .. }
    ));
    let two = "module a ();\nendmodule\nmodule b ();\nendmodule\n";
    assert!(matches!(
        error(two, None),
        LinkError::AmbiguousTop { modules, .. } if modules == ["a", "b"]
    ));
    let ring = "module a ();\n b u ();\nendmodule\nmodule b ();\n a u ();\nendmodule\n";
    assert!(matches!(error(ring, None), LinkError::NoTop { .. }));
    assert!(matches!(
        error(ring, Some("a")),
        LinkError::Recursion { instance, .. } if instance == "u/u"
    ));
    assert!(matches!(
        error("module a ();\n a u ();\nendmodule\n", None),
        LinkError::Recursion { .. }
    ));
}

#[test]
fn flattened_names_must_not_collide() {
    let sub = "module sub ();\n wire n; BUF b (.A(n));\nendmodule\n";
    for body in [
        // An instance, then a net, spelled like a path.
        "sub a ();\n BUF \\a/b ();",
        "BUF \\a/b ();\n sub a ();",
        "sub a ();\n wire \\a/n ;",
        "sub a ();\n BUF u (.A(\\a/b ));",
    ] {
        let source = format!("{sub}module top ();\n {body}\nendmodule\n");
        assert!(
            matches!(error(&source, None), LinkError::NameCollision { .. }),
            "{body}"
        );
    }
}

#[test]
fn an_expansion_is_bounded() {
    // A chain of modules deeper than the bound on levels.
    let mut deep = String::from("module m0 ();\nendmodule\n");
    for level in 1..200 {
        deep += &format!("module m{level} ();\n m{} u ();\nendmodule\n", level - 1);
    }
    assert!(matches!(
        error(&deep, None),
        LinkError::TooLarge { what: "levels", .. }
    ));
    // Two instances a level double the objects at each, and a bus that is
    // declared and never named counts without becoming net bits.
    let buses: Vec<String> = (0..1000).map(|bus| format!("w{bus}")).collect();
    let mut wide = format!(
        "module m0 ();\n wire [1:0] {};\nendmodule\n",
        buses.join(", ")
    );
    for level in 1..20 {
        let below = level - 1;
        wide += &format!("module m{level} ();\n m{below} a (), b ();\nendmodule\n");
    }
    assert!(matches!(
        error(&wide, None),
        LinkError::TooLarge {
            what: "objects",
            ..
        }
    ));
}

#[test]
fn an_inout_port_joins_both_sides() {
    let library = library();
    let source = "module pass (io);\n inout io;\n BUF b (.A(io));\nendmodule\n\
                  module top (a, p);\n input a; inout p; wire w;\n \
                  BUF d (.A(a), .Z(w));\n pass u (.io(w)), v (.io(p));\nendmodule\n";
    let netlist = linked(source, None, &library);
    assert_eq!(wire(&netlist, "w"), ["w", "u/io"]);
    assert_eq!(driver(&netlist, "u/io").unwrap(), "d/Z");
    assert_eq!(wire(&netlist, "p"), ["p", "v/io"]);
    assert_eq!(loads(&netlist, "p"), ["p", "v/b/A"]);
}

#[test]
fn escaped_identifiers_inside_a_module_instance() {
    let library = library();
    let source = "module sub (i);\n input i; wire \\n.1 ;\n BUF \\b.1 (.A(i), .Z(\\n.1 ));\n \
                  BUF c (.A(\\n.1 ));\nendmodule\n\
                  module top (a);\n input a;\n sub \\u.1 (.i(a));\nendmodule\n";
    let netlist = linked(source, None, &library);
    assert_eq!(netlist.instances[0].name, "u.1/b.1");
    assert!(netlist.net("\\u.1 /\\n.1 ").is_some());
    for good in [
        "set_load 1 [get_nets u.1/n.1]",
        "set_disable_timing [get_cells u.1/b.1]",
        "set_false_path -through [get_pins u.1/b.1/A]",
    ] {
        let read = sdc::parse(good, &netlist, &library);
        assert!(read.is_ok(), "{good}: {:?}", read.err());
    }
}

const DIVIDED: &str = "\
module stage (ck, d, q);
  input ck, d; output q;
  wire n;
  DFF ff (.CK(ck), .D(d), .Q(n));
  BUF out (.A(n), .Z(q));
endmodule
module top (clk, din, dout, buffered, other);
  input clk, din; output dout, buffered, other;
  stage u_sub (.ck(clk), .d(din), .q(dout));
  INV direct (.A(din), .ZN(other));
  BUF last (.A(dout), .Z(buffered));
endmodule
";

fn constraints(
    netlist: &Netlist<'_>,
    library: &Library,
    sdc: &str,
) -> Result<TimingConstraints, String> {
    let sdc = sdc::parse(sdc, netlist, library).map_err(|error| error.to_string())?;
    TimingConstraints::try_from(&sdc).map_err(|error| error.to_string())
}

const BASE: &str = "create_clock -name clk -period 100 [get_ports clk]\n\
                    set_input_delay 10 -clock clk [get_ports din]\n\
                    set_input_transition 10 [get_ports {clk din}]\n\
                    set_output_delay 1 -clock clk [get_ports {dout buffered other}]\n";

#[test]
fn sdc_names_cells_pins_nets_and_boundary_pins() {
    let library = library();
    let netlist = linked(DIVIDED, None, &library);
    let read = |extra: &str| constraints(&netlist, &library, &format!("{BASE}{extra}\n"));
    for good in [
        "set_disable_timing [get_cells u_sub/ff]",
        "set_false_path -through [get_pins u_sub/ff/Q]",
        "set_false_path -through [get_nets u_sub/n]",
        "set_load 3 [get_nets u_sub/n]",
        "set_false_path -through [get_pins u_sub/d]",
        "set_false_path -through [get_pins u_sub/q]",
        "create_generated_clock -name g -source [get_pins u_sub/ck] -divide_by 2 [get_pins u_sub/q]",
    ] {
        assert!(read(good).is_ok(), "{good}: {:?}", read(good).err());
    }
    for (bad, needle) in [
        ("set_false_path -from [get_pins u_sub/d]", "module instance"),
        ("set_case_analysis 0 [get_pins u_sub/d]", "module instance"),
        ("set_max_fanout 2 [get_pins u_sub/d]", "module instance"),
        // `din` also loads `direct`, so its driver is not the pin.
        (
            "create_generated_clock -name g -source [get_ports clk] -divide_by 2 [get_pins u_sub/d]",
            "driver's side",
        ),
        (
            "create_generated_clock -name g -divide_by 2 -source [get_pins u_sub/ck] [get_pins u_sub/d]",
            "driver's side",
        ),
        // Distinct source names still count as two, even on the same wire.
        (
            "create_generated_clock -name g -divide_by 2 -source [get_pins {u_sub/q u_sub/out/Z}] [get_pins u_sub/ff/Q]",
            "several pins",
        ),
        ("set_disable_timing [get_cells u_sub]", "module instance"),
        ("set_false_path -through [get_pins u_sub/nope]", "nope"),
    ] {
        let error = read(bad).expect_err(bad);
        assert!(error.contains(needle), "{bad}: {error}");
    }
}

#[test]
fn port_fanout_counts_loads_across_a_module_boundary_once() {
    let mut library = library();
    library.default_fanout_load = Some(1.5);
    let netlist = linked(DIVIDED, None, &library);
    let sdc = format!(
        "{BASE}set_max_fanout 4 [current_design]\n\
         set_false_path -through [get_pins u_sub/q]\n\
         set_max_fanout 2 [get_ports din]"
    );
    let timing = constraints(&netlist, &library, &sdc).unwrap();
    let result = sta::analyze(&netlist, &timing).unwrap();
    assert!(result.unmatched.is_empty());
    let report = guidance(&netlist, &library, &timing, &result, &Default::default()).unwrap();

    // din drives direct/A in the parent and u_sub/ff/D in the child.
    for name in ["din", "u_sub/d"] {
        let net = report.nets.iter().find(|net| net.net_name == name).unwrap();
        assert_eq!(net.sink_count, 2);
        assert_eq!(net.fanout_load, 3.0);
        assert_eq!(net.max_fanout_limit, Some(2.0));
        assert_eq!(net.fanout_limit_source, Some(LimitSource::SdcPort));
        assert_eq!(net.fanout_slack, Some(-1.0));
    }
    let violations: Vec<_> = report
        .violations
        .iter()
        .filter(|v| v.kind == Limit::MaxFanout)
        .map(|v| v.pin.as_str())
        .collect();
    assert_eq!(violations, ["din"]);
}

#[test]
fn a_boundary_through_stage_matches_port_and_cell_loads() {
    let library = library();
    let netlist = linked(DIVIDED, None, &library);
    for (extra, outputs_timed) in [
        ("", true),
        ("set_false_path -through [get_pins u_sub/q]", false),
    ] {
        let timing = constraints(&netlist, &library, &format!("{BASE}{extra}")).unwrap();
        let result = sta::analyze(&netlist, &timing).unwrap();
        assert!(result.unmatched.is_empty());
        for analysis in [sta::Analysis::Min, sta::Analysis::Max] {
            let timed = |end| {
                result
                    .paths
                    .iter()
                    .any(|p| p.endpoint == end && p.analysis == analysis)
            };
            assert_eq!(timed("dout"), outputs_timed);
            assert_eq!(timed("buffered"), outputs_timed);
            assert!(timed("other"));
        }
    }

    let extra = "set_false_path -through [get_pins u_sub/q] -to [get_ports other]";
    let timing = constraints(&netlist, &library, &format!("{BASE}{extra}")).unwrap();
    let result = sta::analyze(&netlist, &timing).unwrap();
    assert_eq!(result.unmatched.len(), 1);
    let command = &result.unmatched[0].command;
    assert!(
        command.contains("[get_ports dout]") && command.contains("[get_pins last/A]"),
        "{command}"
    );
}

#[test]
fn spef_names_hierarchical_nets_and_pins_under_any_divider() {
    let library = library();
    let netlist = linked(DIVIDED, None, &library);
    let timing = constraints(&netlist, &library, BASE).unwrap();
    for (divider, separator) in [("/", "/"), (".", ".")] {
        let file = format!(
            "*SPEF \"IEEE 1481-1998\"\n*DESIGN \"top\"\n*DATE \"\"\n*VENDOR \"\"\n\
             *PROGRAM \"\"\n*VERSION \"\"\n*DESIGN_FLOW \"\"\n*DIVIDER {divider}\n\
             *DELIMITER :\n*BUS_DELIMITER [ ]\n*T_UNIT 1 PS\n*C_UNIT 1 FF\n\
             *R_UNIT 1 KOHM\n*L_UNIT 1 HENRY\n\n\
             *D_NET u_sub{separator}n 5\n*CONN\n\
             *I u_sub{separator}ff:Q O\n*I u_sub{separator}out:A I\n\
             *CAP\n1 u_sub{separator}out:A 5\n\
             *RES\n1 u_sub{separator}ff:Q u_sub{separator}out:A 1\n*END\n"
        );
        let spef = spef::parse(&file).unwrap();
        let result = sta::analyze_with_spef(&netlist, &timing, &spef);
        assert!(result.is_ok(), "{divider}: {:?}", result.err());

        // Binding the netlist to each corner's library keeps its hierarchy,
        // so the same names resolve at every corner.
        let corners = ["first", "second"].map(|name| {
            let mut corner = sta::Corner::new(name, &library);
            corner.spef = Some(&spef);
            corner
        });
        let multi = sta::analyze_linked_corners(&netlist, &timing, &corners).unwrap();
        let standalone = result.unwrap();
        for corner in &multi.corners {
            assert_eq!(corner.result, standalone, "{divider} {}", corner.name);
        }
    }
}
