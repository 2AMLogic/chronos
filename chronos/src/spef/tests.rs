use super::*;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const HEADER: &str = r#"*SPEF "IEEE 1481-1999"
*DESIGN "chip"
*DATE "synthetic"
*VENDOR "chronos"
*PROGRAM "fixture"
*VERSION "1"
*DESIGN_FLOW "PIN_CAP NONE"
*DIVIDER /
*DELIMITER :
*BUS_DELIMITER [ ]
*T_UNIT 1 PS
*C_UNIT 1 FF
*R_UNIT 1 KOHM
*L_UNIT 1 UH
"#;

// 1 kΩ to the branch point, then 2 and 4 kΩ to the leaves. The coupling
// partner belongs to another net and appears first in one of the records.
const BRANCH: &str = r#"*NAME_MAP
*1 data[3]
*2 top/\left.block
*3 right
*PORTS
src I
*D_NET *1 9.5
*CONN
*P src I *C 3 4 *S 2 4
*I *2:A I *L 12
*I *3:B I
*CAP
1 *1:1 1
2 *2:A 2
3 *3:B 3
4 neighbor:4 *2:A 1
5 *3:B neighbor:9 2
*RES
1 *2:A *1:1 2
2 *1:1 src 1
3 *3:B *1:1 4
*END
"#;

#[test]
fn asymmetric_branch_with_name_map_and_coupling() {
    let spef = parse(&format!("{HEADER}{BRANCH}")).unwrap();
    assert_eq!(spef.header.design, "chip");
    assert_eq!(spef.header.bus_delimiter, ('[', Some(']')));
    assert_eq!(spef.header.inductance.factor(), 1e-6);
    let net = &spef.nets[0];
    assert_eq!(net.name, "data[3]");
    assert_eq!(net.connections[1].node, r"top/\left.block:A");
    assert_eq!(net.connections[1].load_ff, Some(12.));
    assert_eq!(net.total_cap_ff(), 9.);
    assert_eq!(net.cap_drift_ff(), -0.5);
    let delays = net.elmore_delays_ps().unwrap();
    assert_eq!(delays.len(), 2);
    assert_eq!(delays[r"top/\left.block:A"], 9. + 2. * 3.);
    assert_eq!(delays["right:B"], 9. + 4. * 5.);
}

#[test]
fn a_rooted_tree_adds_pin_capacitances_at_their_nodes() {
    let spef = parse(&format!("{HEADER}{BRANCH}")).unwrap();
    let net = &spef.nets[0];
    let (left, right) = (r"top/\left.block:A", "right:B");
    // 10 fF at the left leaf: 1 kΩ and then 2 kΩ carry it as well.
    let delays = net.elmore_delays_from_ps("src", &[(left, 10.)]).unwrap();
    assert_eq!(delays[left], 9. + 2. * 3. + (1. + 2.) * 10.);
    assert_eq!(delays[right], 9. + 4. * 5. + 1. * 10.);
    // A capacitance at the driver is behind no resistor.
    assert_eq!(
        net.elmore_delays_from_ps("src", &[("src", 10.)]).unwrap(),
        net.elmore_delays_ps().unwrap()
    );

    // Rooted at a leaf, whatever direction the file gives it: the 9 fF of
    // the net less the 3 fF at that leaf lie beyond its 2 kΩ.
    let delays = net.elmore_delays_from_ps(left, &[]).unwrap();
    assert_eq!(delays.len(), 2);
    assert_eq!(delays["src"], 2. * 6. + 1. * 0.);
    assert_eq!(delays[right], 2. * 6. + 4. * 5.);

    // Only a connection can drive, and a pin sits on a node of the tree.
    assert_eq!(
        net.elmore_delays_from_ps("data[3]:1", &[]),
        Err(TreeError::MissingDriver)
    );
    assert_eq!(
        net.elmore_delays_from_ps("src", &[("elsewhere:Z", 1.)]),
        Err(TreeError::Disconnected {
            node: "elsewhere:Z".into()
        })
    );
}

#[test]
fn a_rooted_tree_refuses_a_pin_capacitance_that_is_negative_or_not_finite() {
    let spef = parse(&format!("{HEADER}{BRANCH}")).unwrap();
    let net = &spef.nets[0];
    let (left, right) = (r"top/\left.block:A", "right:B");
    // At a load under either spelling, at the driver and at an internal node.
    // Each entry is checked by itself: 10 fF beside it at the same node does
    // not make a negative one a capacitance.
    for node in [left, r"righ\t:B", "src", "data[3]:1"] {
        for cap_ff in [
            -3.,
            -f64::MIN_POSITIVE,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert_eq!(
                net.elmore_delays_from_ps("src", &[(left, 10.), (node, cap_ff)]),
                Err(TreeError::InvalidExtraCap { node: node.into() }),
                "{cap_ff} fF at {node}"
            );
        }
    }
    // The two-moment model refuses the same capacitance at the same load.
    assert_eq!(
        net.two_moment_delays_ps(|load| if load.node == left { -3. } else { 0. })
            .unwrap_err(),
        net.elmore_delays_from_ps("src", &[(left, -3.)])
            .unwrap_err()
    );
    // Zero of either sign is a capacitance, and adds nothing.
    assert_eq!(
        net.elmore_delays_from_ps("src", &[(left, 0.), (right, -0.)]),
        net.elmore_delays_ps()
    );
}

#[test]
fn both_delay_models_match_equivalent_node_spellings() {
    // The 1 kΩ wire charges half the 2 fF coupling plus the 2 fF receiver pin.
    for (connection, coupling, resistor, driver, pin) in [
        ("u2:A", "u1:ZN u2:A", "u1:ZN u2:A", "u1:ZN", "u2:A"),
        ("u2:A", r"u1:ZN u\2:A", "u1:ZN u2:A", "u1:ZN", "u2:A"),
        (r"u\2:A", "u2:A u1:ZN", r"u\1:ZN u2:A", r"u1:Z\N", r"u2:\A"),
    ] {
        let body = format!(
            "{HEADER}*D_NET n 2\n*CONN\n*I u1:ZN O\n*I {connection} I\n\
             *CAP\n1 {coupling} 2\n*RES\n1 {resistor} 1\n*END"
        );
        let net = &parse(&body).unwrap().nets[0];
        let delays = net.elmore_delays_from_ps(driver, &[(pin, 2.)]).unwrap();
        assert_eq!(delays[connection], 3., "{coupling}");
        assert_eq!(net.elmore_delays_ps().unwrap()[connection], 1.);
        let moments = net
            .two_moment_delays_ps(|load| {
                assert_eq!(load.node, connection);
                2.
            })
            .unwrap();
        assert_eq!(moments[connection].elmore_ps, delays[connection]);
    }
}

#[test]
fn public_elmore_keeps_coupling_to_a_literal_divider_outside_the_tree() {
    for divider in ['/', '|'] {
        let header = HEADER.replace("*DIVIDER /", &format!("*DIVIDER {divider}"));
        let local = format!("top{divider}u:A");
        let external = format!(r"top\{divider}u:A");
        let text = format!(
            "{header}*D_NET n 4\n*CONN\n*P src I\n*I {local} I\n\
             *CAP\n1 {local} 2\n2 src {external} 2\n*RES\n1 src {local} 1\n*END"
        );
        let net = &parse(&text).unwrap().nets[0];
        // Only the grounded 2 fF is behind the receiver's 1 kΩ resistor.
        assert_eq!(net.elmore_delays_ps().unwrap()[&local], 2.);
        assert_eq!(
            net.elmore_delays_from_ps(&external, &[]),
            Err(TreeError::MissingDriver)
        );
    }
}

#[test]
fn public_elmore_keeps_hierarchical_and_literal_branches_distinct() {
    for divider in ['/', '|'] {
        let header = HEADER.replace("*DIVIDER /", &format!("*DIVIDER {divider}"));
        // Cover both an instance pin and a port with no pin delimiter.
        for (kind, pin, direction) in [("*I", ":A", "I"), ("*P", "", "O")] {
            let path = format!("top{divider}u{pin}");
            let literal = format!(r"top\{divider}u{pin}");
            let text = format!(
                "{header}*D_NET n 3\n*CONN\n*P src I\n{kind} {path} {direction}\n{kind} {literal} {direction}\n\
                 *CAP\n1 {path} 1\n2 {literal} 2\n*RES\n1 src {path} 1\n2 src {literal} 1\n*END"
            );
            let net = &parse(&text).unwrap().nets[0];
            let delays = net.elmore_delays_ps().unwrap();
            assert_eq!((delays[&path], delays[&literal]), (1., 2.));
            let loaded = net.elmore_delays_from_ps("src", &[(&literal, 3.)]).unwrap();
            assert_eq!((loaded[&path], loaded[&literal]), (1., 5.));
        }
    }
}

#[test]
fn public_elmore_uses_the_files_pin_and_bus_delimiters() {
    let header = HEADER
        .replace("*DELIMITER :", "*DELIMITER .")
        .replace("[ ]", "< >");
    // A bus bit, a name with literal angle brackets, and a name with a
    // literal dot are three different leaves. Each wire has 1 kΩ resistance.
    let body = r"*D_NET n 6
*CONN
*P src I
*I u.A<1> I
*I u.A\<1\> I
*P u\.A<1> O
*CAP
1 u.A<01> 1
2 u.A\<1\> 2
3 u\.A<1> 3
*RES
1 src u.A<1> 1
2 src u.A\<1\> 1
3 src u\.A<1> 1
*END";
    let net = &parse(&format!("{header}{body}")).unwrap().nets[0];
    let delays = net.elmore_delays_ps().unwrap();
    assert_eq!(delays["u.A<1>"], 1.);
    assert_eq!(delays[r"u.A\<1\>"], 2.);
    assert_eq!(delays[r"u\.A<1>"], 3.);
}

#[test]
fn unit_headers_convert_quantities_once() {
    let header = HEADER
        .replace("1 PS", "2 NS")
        .replace("1 FF", "1 PF")
        .replace("1 KOHM", "1 OHM");
    let text = "*D_NET n 0.002\n*CONN\n*I drv:Y O *S 0.002 0.003\n*P out O\n*CAP\n1 out 0.002\n*RES\n1 out drv:Y 500\n*END";
    let spef = parse(&format!("{header}{text}")).unwrap();
    let net = &spef.nets[0];
    assert_eq!(net.connections[0].slew_ps, Some([4., 6.]));
    assert_eq!(net.total_cap_ff(), 2.);
    assert_eq!(net.cap_drift_ff(), 0.);
    assert_eq!(net.elmore_delays_ps().unwrap()["out"], 1.);
}

#[test]
fn uniform_ladder_matches_closed_form() {
    let n = 512;
    let mut body = format!(
        "{HEADER}*D_NET n {}\n*CONN\n*P n:0 I\n*P n:{n} O\n*CAP\n",
        3 * n
    );
    for stage in 1..=n {
        body.push_str(&format!("{stage} n:{stage} 3\n"));
    }
    body.push_str("*RES\n");
    for stage in (1..=n).rev() {
        body.push_str(&format!("{stage} n:{} n:{stage} 2\n", stage - 1));
    }
    body.push_str("*END\n");
    let net = &parse(&body).unwrap().nets[0];
    assert_eq!(net.total_cap_ff(), f64::from(3 * n));
    assert_eq!(
        net.elmore_delays_ps().unwrap()[&format!("n:{n}")],
        f64::from(2 * 3 * n * (n + 1) / 2)
    );
}

#[test]
fn reports_cycles_and_floating_nodes() {
    let prefix = format!("{HEADER}*D_NET n 0\n*CONN\n*I d O\n*P s O\n*RES\n1 d s 1\n");
    for edge in ["2 s d 2", "2 s s 0", "2 s x 2\n3 x d 2"] {
        let spef = parse(&format!("{prefix}{edge}\n*END")).unwrap();
        assert!(matches!(
            spef.nets[0].elmore_delays_ps(),
            Err(TreeError::Cycle { .. })
        ));
    }
    for body in ["*CONN\n*P d I\n*I s I", "*CONN\n*P d I\n*CAP\n1 s 2"] {
        let spef = parse(&format!("{HEADER}*D_NET n 2\n{body}\n*END")).unwrap();
        assert_eq!(
            spef.nets[0].elmore_delays_ps(),
            Err(TreeError::Disconnected { node: "s".into() })
        );
    }
}

#[test]
fn diagnostics_identify_bad_token_by_byte_range() {
    for (src, bad) in [
        (HEADER.replace("UH", "ohm"), "ohm"),
        (HEADER.replace("1 PS", "0 PS"), "0"),
        (format!("{HEADER}*D_NET café bogus\n"), "bogus"),
        (format!("{HEADER}*D_NET *404 0\n"), "*404"),
        (
            format!("{HEADER}*NAME_MAP\n*1 n\n*D_NET *1oops 0\n"),
            "*1oops",
        ),
        (format!("{HEADER}*D_NET n 1\n*CONN\n*I i:A X\n*END"), "X"),
        (format!("{HEADER}*D_NET n 1\n*CAP\n1 n:1 -1\n*END"), "-1"),
    ] {
        let span = parse(&src).unwrap_err().span;
        assert_eq!(&src[span.start.offset..span.end.offset], bad);
    }
    let src = format!("{HEADER}{BRANCH}");
    for (end, _) in src.char_indices() {
        let _ = parse(&src[..end]);
    }
}

#[test]
fn two_nets_share_a_name_map_with_alternate_separators() {
    let header = HEADER
        .replace("*DIVIDER /", "*DIVIDER |")
        .replace("*DELIMITER :", "*DELIMITER .")
        .replace("[ ]", "<>");
    let body = r#"*NAME_MAP
*1 bus<7>
*2 top|\inst.with.dots
*3 Y
*D_NET *1 4
*CONN
*I *2.*3 O
*P *1 B
*CAP
1 *1 4
*RES
1 *2.*3 *1 0.5
*END
*D_NET net2 2
*CONN
*P \d.*3 I
*I top\.\*3.A I
*CAP
1 top\.\*3.A 2
*RES
1 \d.*3 top\.\*3.A 1
*END
"#;
    let spef = parse(&format!("{header}{body}").replace('\n', "\r\n")).unwrap();
    assert_eq!(spef.nets.len(), 2);
    assert_eq!(spef.header.bus_delimiter, ('<', Some('>')));
    assert_eq!(spef.nets[0].connections[0].node, r"top|\inst.with.dots.Y");
    assert_eq!(spef.nets[0].elmore_delays_ps().unwrap()["bus<7>"], 2.);
    assert_eq!(spef.nets[1].elmore_delays_ps().unwrap()[r"top\.\*3.A"], 2.);
}

#[test]
fn local_coupling_budget_and_bidirectional_driver() {
    let body =
        "*D_NET n 6\n*CONN\n*P p B\n*I a I\n*I b I\n*CAP\n1 a b 6\n*RES\n1 p a 2\n2 p b 4\n*END";
    let spef = parse(&format!("{HEADER}{body}")).unwrap();
    let net = &spef.nets[0];
    let delays = net.elmore_delays_ps().unwrap();
    assert_eq!(
        (net.cap_drift_ff(), delays["a"], delays["b"]),
        (0., 6., 12.)
    );

    for (pins, error) in [
        ("*P s O", TreeError::MissingDriver),
        ("*P d I\n*I x O", TreeError::MultipleDrivers),
        ("*P d B\n*I x B", TreeError::MultipleDrivers),
    ] {
        let spef = parse(&format!("{HEADER}*D_NET n 0\n*CONN\n{pins}\n*END")).unwrap();
        assert_eq!(spef.nets[0].elmore_delays_ps(), Err(error));
    }
}

#[test]
fn comments_and_truncation_keep_source_positions() {
    let text = format!(
        "{HEADER}*D_NET n 0 /* across\n lines */\n*RES\n1 n:1 // missing endpoint and resistance\n"
    );
    let err = parse(&text).unwrap_err();
    assert_eq!(err.span.start.offset, text.find(" // missing").unwrap());
    assert_eq!(err.span.start, err.span.end);

    let text = format!("{HEADER}*D_NET n 0\n*CAP\n1 n:1 0\n");
    assert_eq!(parse(&text).unwrap_err().span.start.offset, text.len());
    for tail in [
        "*DESIGN \"unterminated",
        "/*",
        "*D_NET *999999999999999999999 0",
        "*D_NET n 1:2:3",
    ] {
        assert!(parse(&format!("{HEADER}{tail}")).is_err(), "{tail}");
    }
}

const SECTIONS: &str = r#"*POWER_NETS
VDD
VDD_SENSE
*GROUND_NETS
*1
*NAME_MAP
*1 VSS
*2 pad
*PHYSICAL_PORTS
*2 B *C 10 20
*PORTS
src I
*DEFINE
width 3
*PDEFINE
*D_NET *1 3
*CAP
1 *2:A 3
*END
"#;

const NET_BLOCKS: &str = r#"*PORTS
src I
*R_NET other 0.5
*CONN
*I u1:Z O
*I u2:A I
*END
*D_NET a 0
*CAP
1 a 0
*END
*D_PNET pkg 0
*END
*D_NET b 0
*END
*R_PNET pkg2 0
*END
"#;

fn skipped_text<'a>(spef: &'a Spef, src: &'a str) -> Vec<(&'a str, &'a str)> {
    spef.skipped
        .iter()
        .map(|skip| {
            (
                skip.name.as_str(),
                &src[skip.span.start.offset..skip.span.end.offset],
            )
        })
        .collect()
}

#[test]
fn skips_metadata_sections_and_reports_their_spans() {
    let src = format!("{HEADER}*POWER_NETS VDD\n*GROUND_NETS VSS\n*D_NET n 0\n*END\n");
    let spef = parse(&src).unwrap();
    assert_eq!(spef.nets[0].name, "n");
    assert_eq!(
        skipped_text(&spef, &src),
        [
            ("*POWER_NETS", "*POWER_NETS VDD"),
            ("*GROUND_NETS", "*GROUND_NETS VSS")
        ]
    );

    let src = format!("{HEADER}{SECTIONS}");
    let spef = parse(&src).unwrap();
    assert_eq!(spef.nets.len(), 1);
    assert_eq!(spef.nets[0].name, "VSS");
    assert_eq!(
        skipped_text(&spef, &src),
        [
            ("*POWER_NETS", "*POWER_NETS\nVDD\nVDD_SENSE"),
            ("*GROUND_NETS", "*GROUND_NETS\n*1"),
            ("*PHYSICAL_PORTS", "*PHYSICAL_PORTS\n*2 B *C 10 20"),
            ("*DEFINE", "*DEFINE\nwidth 3"),
            ("*PDEFINE", "*PDEFINE"),
        ]
    );
}

#[test]
fn skips_reduced_and_package_nets_through_end() {
    let src = format!("{HEADER}{NET_BLOCKS}");
    let spef = parse(&src).unwrap();
    let names: Vec<_> = spef.nets.iter().map(|net| net.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(
        skipped_text(&spef, &src),
        [
            (
                "*R_NET",
                "*R_NET other 0.5\n*CONN\n*I u1:Z O\n*I u2:A I\n*END",
            ),
            ("*D_PNET", "*D_PNET pkg 0\n*END"),
            ("*R_PNET", "*R_PNET pkg2 0\n*END"),
        ]
    );
    for (end, _) in src.char_indices() {
        let _ = parse(&src[..end]);
    }
}

#[test]
fn unknown_and_unterminated_records_still_fail() {
    for prefix in ["*POWER_NETS\nVDD\n", "*R_NET n 0\n*END\n"] {
        let src = format!("{HEADER}{prefix}*BOGUS 1\n*D_NET n 0\n*END\n");
        let span = parse(&src).unwrap_err().span;
        assert_eq!(&src[span.start.offset..span.end.offset], "*BOGUS");
    }
    for block in ["*R_NET", "*D_PNET", "*R_PNET"] {
        for (prefix, body) in [
            ("*PORTS\nsrc I\n", ""),
            ("*PORTS\nsrc I\n", "*CONN\n*I u1:A I\n"),
            ("*D_NET n 0\n*END\n", ""),
        ] {
            let src = format!("{HEADER}{prefix}{block} m 0\n{body}");
            let error = parse(&src).unwrap_err();
            assert_eq!(error.span.start.offset, src.len());
        }
    }
}

#[test]
fn skipped_net_requires_end_before_the_next_net() {
    for block in ["*R_NET", "*D_PNET", "*R_PNET"] {
        for next in ["*D_NET", "*R_NET", "*D_PNET", "*R_PNET"] {
            let src = format!("{HEADER}{block} old 0\n{next} keep 0\n*END\n");
            let error = parse(&src).unwrap_err();
            assert_eq!(error.message, format!("missing *END for {block}"));
            assert_eq!(&src[error.span.start.offset..error.span.end.offset], next);
        }

        let src = format!("{HEADER}{block} old 0\n*END\n*D_NET keep 0\n*END\n");
        let spef = parse(&src).unwrap();
        assert_eq!(spef.nets.len(), 1);
        assert_eq!(spef.nets[0].name, "keep");
        let skipped = format!("{block} old 0\n*END");
        assert_eq!(skipped_text(&spef, &src), [(block, skipped.as_str())]);
    }
}

const LN_2: f64 = std::f64::consts::LN_2;
const LN_9: f64 = 2.197_224_577_336_219_6;

// Relative error allowed between the two-moment estimate and the ngspice step
// response at every load of the nets marked bounded in the ngspice test. With
// ngspice-47 the widest were 19 % for the delay and 76 % for the slew, both at
// the light end of the uneven net.
const DELAY_ERROR_BOUND: f64 = 0.25;
const SLEW_ERROR_BOUND: f64 = 0.80;

// A resistive tree for the two-moment tests. Node `n0` is the driver. Node
// `nk` hangs from `n{parent[k]}` through `resistor[k]` ohms and has `cap[k]`
// fF to ground.
struct Circuit {
    parent: Vec<usize>,
    resistor: Vec<f64>,
    cap: Vec<f64>,
    // The second terminal is None when the partner belongs to another net.
    coupling: Vec<(usize, Option<usize>, f64)>,
    // Receiver pin capacitance per node in fF, passed as extra capacitance.
    pin: Vec<f64>,
    loads: Vec<usize>,
}

fn ladder(sections: usize, loads: &[usize]) -> Circuit {
    let mut resistor = vec![0.];
    resistor.extend(std::iter::repeat_n(1e3, sections));
    let mut cap = vec![0.];
    cap.extend(std::iter::repeat_n(10., sections));
    Circuit {
        parent: std::iter::once(0).chain(0..sections).collect(),
        resistor,
        cap,
        coupling: vec![],
        pin: vec![0.; sections + 1],
        loads: loads.to_vec(),
    }
}

// A trunk of four sections, then branches of three, two and two sections.
fn branched() -> Circuit {
    Circuit {
        parent: vec![0, 0, 1, 2, 3, 4, 5, 6, 4, 8, 4, 10],
        resistor: vec![
            0., 250., 250., 250., 250., 600., 600., 600., 800., 800., 1000., 1000.,
        ],
        cap: vec![0., 5., 5., 5., 5., 6., 6., 15., 7., 7., 4., 30.],
        coupling: vec![],
        pin: vec![0.; 12],
        loads: vec![7, 9, 11],
    }
}

// Two stubs from one node: a light sink, and a sink with a 30 fF receiver.
fn uneven() -> Circuit {
    Circuit {
        parent: vec![0, 0, 1, 1],
        resistor: vec![0., 200., 900., 900.],
        cap: vec![0., 8., 3., 3.],
        coupling: vec![],
        pin: vec![0., 0., 0., 30.],
        loads: vec![2, 3],
    }
}

fn ohm_header() -> String {
    HEADER.replace("*R_UNIT 1 KOHM", "*R_UNIT 1 OHM")
}

// The circuit as one `*D_NET` block.
fn net_text(circuit: &Circuit) -> String {
    let declared = circuit.cap.iter().sum::<f64>()
        + circuit.coupling.iter().map(|(_, _, cap)| cap).sum::<f64>();
    let mut text = format!("{}*D_NET t {declared}\n*CONN\n*P n0 I\n", ohm_header());
    for k in &circuit.loads {
        text.push_str(&format!("*I n{k} I\n"));
    }
    text.push_str("*CAP\n");
    let mut index = 1;
    for (k, cap) in circuit.cap.iter().enumerate().skip(1) {
        if *cap > 0. {
            text.push_str(&format!("{index} n{k} {cap}\n"));
            index += 1;
        }
    }
    for (a, b, cap) in &circuit.coupling {
        let other = b.map_or_else(|| "other".to_owned(), |b| format!("n{b}"));
        text.push_str(&format!("{index} n{a} {other} {cap}\n"));
        index += 1;
    }
    text.push_str("*RES\n");
    for k in 1..circuit.parent.len() {
        text.push_str(&format!(
            "{index} n{k} n{} {}\n",
            circuit.parent[k], circuit.resistor[k]
        ));
        index += 1;
    }
    text.push_str("*END\n");
    text
}

fn node_id(node: &str) -> usize {
    node[1..].parse().unwrap()
}

fn pin_caps(circuit: &Circuit) -> impl Fn(&Connection) -> f64 + '_ {
    move |connection| circuit.pin[node_id(&connection.node)]
}

// Gaussian elimination with partial pivoting: the `x` of `a x = b`.
fn solve(a: &[Vec<f64>], b: &[f64]) -> Vec<f64> {
    let n = b.len();
    let mut rows: Vec<Vec<f64>> = a
        .iter()
        .zip(b)
        .map(|(row, value)| {
            let mut row = row.clone();
            row.push(*value);
            row
        })
        .collect();
    for col in 0..n {
        let pivot = (col..n)
            .max_by(|&x, &y| rows[x][col].abs().total_cmp(&rows[y][col].abs()))
            .unwrap();
        rows.swap(col, pivot);
        let (done, rest) = rows.split_at_mut(col + 1);
        let pivot_row = &done[col];
        for row in rest {
            let factor = row[col] / pivot_row[col];
            for (cell, &piv) in row[col..=n].iter_mut().zip(&pivot_row[col..=n]) {
                *cell -= factor * piv;
            }
        }
    }
    let mut x = vec![0.; n];
    for r in (0..n).rev() {
        let rest: f64 = (r + 1..n).map(|c| rows[r][c] * x[c]).sum();
        x[r] = (rows[r][n] - rest) / rows[r][r];
    }
    x
}

// `G^-1 C 1` and `G^-1 C G^-1 C 1` for every node but the driver, indexed by
// node minus one, in ps and ps^2. The driver is an ideal source, so only the
// other nodes form `G`.
fn dense_moments(circuit: &Circuit) -> (Vec<f64>, Vec<f64>) {
    let nodes = circuit.cap.len();
    let mut ground: Vec<f64> = circuit
        .cap
        .iter()
        .zip(&circuit.pin)
        .map(|(c, p)| c + p)
        .collect();
    for (a, b, cap) in &circuit.coupling {
        match b {
            Some(b) => {
                ground[*a] += cap / 2.;
                ground[*b] += cap / 2.;
            }
            None => ground[*a] += cap,
        }
    }
    let mut g = vec![vec![0.; nodes - 1]; nodes - 1];
    for k in 1..nodes {
        let conductance = 1. / circuit.resistor[k];
        g[k - 1][k - 1] += conductance;
        if circuit.parent[k] != 0 {
            let p = circuit.parent[k] - 1;
            g[p][p] += conductance;
            g[k - 1][p] -= conductance;
            g[p][k - 1] -= conductance;
        }
    }
    let first = solve(&g, &ground[1..]);
    let weighted: Vec<f64> = first.iter().zip(&ground[1..]).map(|(m, c)| m * c).collect();
    let second = solve(&g, &weighted);
    (
        first.iter().map(|m| m * 1e-3).collect(),
        second.iter().map(|m| m * 1e-6).collect(),
    )
}

fn ngspice_on_path(caller: &Path, search_path: &OsStr) -> Option<(PathBuf, Output)> {
    use std::io::ErrorKind::{NotFound, PermissionDenied};

    let name = format!("ngspice{}", std::env::consts::EXE_SUFFIX);
    for dir in std::env::split_paths(search_path) {
        let path = caller.join(dir).join(&name);
        if !path.is_file() {
            continue;
        }
        match Command::new(&path).arg("--version").output() {
            Ok(version) => return Some((path, version)),
            Err(err) if matches!(err.kind(), PermissionDenied | NotFound) => continue,
            Err(err) => panic!("could not run {}: {err}", path.display()),
        }
    }
    None
}

/// Set by CI, which builds the pinned ngspice and puts it on the path, so
/// that a test reaching for a missing simulator fails instead of skipping.
const REQUIRE_NGSPICE: &str = "CHRONOS_REQUIRE_NGSPICE";

/// The outcome of a live comparison that found no ngspice: a failure under
/// `CHRONOS_REQUIRE_NGSPICE`, as in CI, and otherwise a skip that says `why`
/// it was not simulated.
fn no_ngspice(why: &str) {
    if std::env::var_os(REQUIRE_NGSPICE).is_some_and(|value| !value.is_empty()) {
        panic!(
            "{REQUIRE_NGSPICE} is set, so this test cannot skip: ngspice is not on PATH, so {why}"
        );
    }
    println!("skipping: ngspice is not on PATH, so {why}");
}

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new_in(parent: &Path) -> Self {
        let pid = std::process::id();
        let mut attempt = 0_u64;
        loop {
            let path = parent.join(format!("chronos-spef-{pid}-{attempt}"));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => attempt += 1,
                Err(err) => panic!("could not create {}: {err}", path.display()),
            }
        }
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
#[test]
fn ngspice_lookup_skips_non_executables_and_resolves_relative_entries() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let dir = ScratchDir::new_in(&std::env::temp_dir());
    let caller = dir.0.canonicalize().unwrap();
    let shadow = caller.join("ngspice");
    fs::write(&shadow, "").unwrap();
    fs::set_permissions(&shadow, fs::Permissions::from_mode(0o644)).unwrap();
    let search_path = std::env::join_paths([".", "bin"]).unwrap();
    assert!(ngspice_on_path(&caller, &search_path).is_none());

    let bin = caller.join("bin");
    fs::create_dir(&bin).unwrap();
    let executable = bin.join("ngspice");
    // TMPDIR may be mounted noexec. Keep only the link on that filesystem.
    symlink("/bin/sh", &executable).unwrap();
    let expected = Command::new(&executable).arg("--version").output().unwrap();
    let (found, version) = ngspice_on_path(&caller, &search_path).unwrap();
    assert_eq!(found, executable);
    assert_eq!(version, expected);
}

#[test]
fn scratch_cleanup_preserves_an_existing_directory() {
    let parent = ScratchDir::new_in(&std::env::temp_dir());
    let existing = ScratchDir::new_in(&parent.0);
    let marker = existing.0.join("keep");
    fs::write(&marker, "original").unwrap();
    let acquired = ScratchDir::new_in(&parent.0);
    let path = acquired.0.clone();
    assert_ne!(path, existing.0);
    drop(acquired);
    assert!(!path.exists());
    assert_eq!(fs::read_to_string(marker).unwrap(), "original");
}

// The circuit as an ngspice deck: a 1 V step with a 1 fs edge, the same
// resistances in ohms and capacitances in fF, and tight tolerances. The
// simulation runs for ten times the largest Elmore delay of its loads.
fn deck(name: &str, circuit: &Circuit, elmore_ps: f64) -> String {
    let stop = 10. * elmore_ps.max(1.);
    let step = stop / 40_000.;
    let mut text = format!(
        "* {name}\nVstep src 0 PULSE(0 1 1p 1f 1f {}p {}p\n",
        2. * stop,
        3. * stop
    );
    for k in 1..circuit.parent.len() {
        let from = if circuit.parent[k] == 0 {
            "src".to_owned()
        } else {
            format!("n{}", circuit.parent[k])
        };
        text.push_str(&format!("R{k} {from} n{k} {}\n", circuit.resistor[k]));
        let cap = circuit.cap[k] + circuit.pin[k];
        if cap > 0. {
            text.push_str(&format!("C{k} n{k} 0 {cap}f\n"));
        }
    }
    text.push_str(".option reltol=1e-7 abstol=1e-22 vntol=1e-12 chgtol=1e-28\n");
    text.push_str(&format!(".tran {step}p {stop}p\n"));
    for k in &circuit.loads {
        text.push_str(&format!(
            ".meas tran d{k} TRIG v(src) VAL=0.5 RISE=1 TARG v(n{k}) VAL=0.5 RISE=1\n\
             .meas tran s{k} TRIG v(n{k}) VAL=0.1 RISE=1 TARG v(n{k}) VAL=0.9 RISE=1\n"
        ));
    }
    text.push_str(".end\n");
    text
}

fn run_ngspice(ngspice: &Path, dir: &Path, file: &str, deck: &str) -> String {
    fs::write(dir.join(file), deck).unwrap();
    let output = Command::new(ngspice)
        .arg("-b")
        .arg(file)
        .current_dir(dir)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "ngspice failed on {file}:\n{text}");
    text
}

// A `.meas tran` result in the ngspice output, in seconds.
fn measurement(output: &str, name: &str) -> f64 {
    for line in output.lines() {
        let mut words = line.split_whitespace();
        if words.next() == Some(name) && words.next() == Some("=") {
            if let Some(value) = words.next().and_then(|value| value.parse().ok()) {
                return value;
            }
        }
    }
    panic!("no measurement {name} in the ngspice output:\n{output}")
}

#[test]
fn a_single_section_is_exact_with_and_without_receiver_capacitance() {
    for (ohms, cap, pin) in [
        (2e3, 5., 0.),
        (2e3, 5., 3.),
        (1e197, 1e-260, 0.), // C × m1 underflows.
        (1e-195, 1e260, 0.), // C × m1 overflows.
        (1e-200, 1., 0.),    // m2 underflows, but its square root is representable.
    ] {
        let circuit = Circuit {
            parent: vec![0, 0],
            resistor: vec![0., ohms],
            cap: vec![0., cap],
            coupling: vec![],
            pin: vec![0., pin],
            loads: vec![1],
        };
        let net = &parse(&net_text(&circuit)).unwrap().nets[0];
        let tau = ohms * (cap + pin) * 1e-3;
        let delay = net.two_moment_delays_ps(pin_caps(&circuit)).unwrap()["n1"];
        let error = |value: f64, exact: f64| (value / exact - 1.).abs();
        assert!(error(delay.elmore_ps, tau) < 1e-12);
        assert!(
            error(delay.delay_ps, LN_2 * tau) < 1e-12,
            "{delay:?}, τ = {tau}"
        );
        assert!(error(delay.slew_ps, LN_9 * tau) < 1e-12);
    }
}

#[test]
fn a_subnormal_resistance_can_drive_a_finite_delay() {
    let mut net = parse(&net_text(&ladder(1, &[1]))).unwrap().nets.remove(0);
    net.resistors[0].ohms = 1e-320;
    net.capacitors[0].cap_ff = 1e260;
    let tau = (1e-320 * 1e260) * 1e-3;
    let delay = net.two_moment_delays_ps(|_| 0.).unwrap()["n1"];
    assert!((delay.elmore_ps / tau - 1.).abs() < 1e-12);
    assert!((delay.delay_ps / (LN_2 * tau) - 1.).abs() < 1e-12);
    assert!((delay.slew_ps / (LN_9 * tau) - 1.).abs() < 1e-12);
}

#[test]
fn the_two_section_ladder_reproduces_the_issue_tables() {
    let circuit = ladder(2, &[1, 2]);
    let net = &parse(&net_text(&circuit)).unwrap().nets[0];
    let delays = net.two_moment_delays_ps(|_| 0.).unwrap();
    for (node, elmore, delay, slew) in [
        ("n1", 20.000, 12.399, 53.821),
        ("n2", 30.000, 22.056, 58.133),
    ] {
        let at = &delays[node];
        assert_eq!((at.elmore_ps * 1e3).round(), elmore * 1e3, "{node}");
        assert_eq!((at.delay_ps * 1e3).round(), delay * 1e3, "{node}");
        assert_eq!((at.slew_ps * 1e3).round(), slew * 1e3, "{node}");
    }
}

#[test]
fn the_moments_match_a_dense_solve_on_a_branched_tree() {
    let circuit = Circuit {
        parent: vec![0, 0, 1, 2, 3, 4, 5, 6, 4, 8, 4, 10],
        resistor: vec![
            0., 250., 250., 250., 250., 600., 600., 600., 800., 800., 1000., 1000.,
        ],
        cap: vec![0., 5., 5., 0., 5., 6., 6., 15., 7., 7., 4., 30.],
        coupling: vec![(3, None, 3.), (5, Some(8), 2.)],
        pin: vec![0., 0., 0., 0., 0., 0., 0., 15., 0., 5., 0., 30.],
        loads: vec![7, 9, 11],
    };
    let net = &parse(&net_text(&circuit)).unwrap().nets[0];
    let tree = elmore::Tree::build(net, &pin_caps(&circuit)).unwrap();
    let moments = moments::Moments::of(&tree).unwrap();
    let (first, second) = dense_moments(&circuit);
    for (id, name) in tree.names().iter().enumerate() {
        if *name == "n0" {
            assert_eq!(
                (moments.first_ps[id], moments.sqrt_second_ps[id].powi(2)),
                (0., 0.)
            );
            continue;
        }
        let k = node_id(name) - 1;
        assert!(
            (moments.first_ps[id] / first[k] - 1.).abs() < 1e-10,
            "{name}: m1 {} against {}",
            moments.first_ps[id],
            first[k]
        );
        assert!(
            (moments.sqrt_second_ps[id].powi(2) / second[k] - 1.).abs() < 1e-10,
            "{name}: m2 {} against {}",
            moments.sqrt_second_ps[id].powi(2),
            second[k]
        );
    }
    let elmore = net.elmore_delays_ps().unwrap();
    for (node, delay) in &net.two_moment_delays_ps(|_| 0.).unwrap() {
        assert_eq!(delay.elmore_ps, elmore[node]);
    }
    let with_pins = net.two_moment_delays_ps(pin_caps(&circuit)).unwrap();
    for k in circuit.loads {
        let elmore = with_pins[&format!("n{k}")].elmore_ps;
        assert!((elmore / first[k - 1] - 1.).abs() < 1e-10);
    }
}

#[test]
fn slews_add_in_quadrature() {
    assert_eq!(combine_slews_ps(0., 4.), 4.);
    assert_eq!(combine_slews_ps(3., 0.), 3.);
    assert_eq!(combine_slews_ps(3., 4.), 5.);
    assert_eq!(combine_slews_ps(0., 0.), 0.);
}

#[test]
fn degenerate_nets_report_zero_and_bad_nets_are_typed_errors() {
    let zero_resistance = Circuit {
        parent: vec![0, 0, 1, 1],
        resistor: vec![0.; 4],
        cap: vec![0., 4., 3., 7.],
        coupling: vec![],
        pin: vec![0., 0., 2., 5.],
        loads: vec![2, 3],
    };
    let mut no_capacitance = ladder(3, &[2, 3]);
    no_capacitance.cap = vec![0.; 4];
    for circuit in [zero_resistance, no_capacitance] {
        let net = &parse(&net_text(&circuit)).unwrap().nets[0];
        let delays = net.two_moment_delays_ps(pin_caps(&circuit)).unwrap();
        assert_eq!(delays.len(), circuit.loads.len());
        for delay in delays.values() {
            assert_eq!(
                delay,
                &TreeDelay {
                    elmore_ps: 0.,
                    delay_ps: 0.,
                    slew_ps: 0.
                }
            );
        }
    }

    let prefix = format!(
        "{}*D_NET n 0\n*CONN\n*I d O\n*P s O\n*RES\n1 d s 1\n",
        ohm_header()
    );
    for edge in ["2 s d 2", "2 s s 0", "2 s x 2\n3 x d 2"] {
        let net = &parse(&format!("{prefix}{edge}\n*END")).unwrap().nets[0];
        assert!(matches!(
            net.two_moment_delays_ps(|_| 0.),
            Err(TreeError::Cycle { .. })
        ));
    }
    for body in ["*CONN\n*P d I\n*I s I", "*CONN\n*P d I\n*CAP\n1 s 2"] {
        let net = &parse(&format!("{}*D_NET n 2\n{body}\n*END", ohm_header()))
            .unwrap()
            .nets[0];
        assert_eq!(
            net.two_moment_delays_ps(|_| 0.),
            Err(TreeError::Disconnected { node: "s".into() })
        );
    }
    for (pins, error) in [
        ("*P s O", TreeError::MissingDriver),
        ("*P d I\n*I x O", TreeError::MultipleDrivers),
    ] {
        let net = &parse(&format!("{}*D_NET n 0\n*CONN\n{pins}\n*END", ohm_header()))
            .unwrap()
            .nets[0];
        assert_eq!(net.two_moment_delays_ps(|_| 0.), Err(error));
    }

    let good = parse(&net_text(&ladder(1, &[1]))).unwrap().nets[0].clone();
    for extra in [-1., f64::NAN, f64::INFINITY] {
        assert_eq!(
            good.two_moment_delays_ps(|_| extra),
            Err(TreeError::InvalidExtraCap { node: "n1".into() })
        );
    }
    let mut net = good;
    net.resistors[0].ohms = 1e200;
    net.capacitors[0].cap_ff = 1e200;
    assert_eq!(
        net.two_moment_delays_ps(|_| 0.),
        Err(TreeError::DelayOverflow { node: "n1".into() })
    );
    net.resistors[0].ohms = 1e100;
    net.capacitors[0].cap_ff = 1e100;
    assert_eq!(
        net.two_moment_delays_ps(|_| 0.),
        Err(TreeError::MomentOverflow { node: "n1".into() })
    );
}

#[test]
fn a_ladder_of_100_000_nodes_needs_no_recursion() {
    let net = &parse(&net_text(&ladder(100_000, &[100_000]))).unwrap().nets[0];
    let far = &net.two_moment_delays_ps(|_| 0.).unwrap()["n100000"];
    let elmore = 1e3 * 10e-3 * 100_000. * 100_001. / 2.;
    assert!((far.elmore_ps / elmore - 1.).abs() < 1e-9);
    assert!(far.delay_ps > 0. && far.delay_ps < far.elmore_ps);
    assert!(far.slew_ps > 0. && far.slew_ps.is_finite());
}

#[test]
fn ngspice_step_responses_stay_within_the_stated_bounds() {
    let caller = std::env::current_dir().unwrap();
    let Some((ngspice, version)) =
        std::env::var_os("PATH").and_then(|path| ngspice_on_path(&caller, &path))
    else {
        no_ngspice("the estimates were not compared with a simulated step response");
        return;
    };
    let dir = ScratchDir::new_in(&std::env::temp_dir());
    let banner = String::from_utf8_lossy(&version.stdout);
    println!(
        "{}",
        banner
            .lines()
            .find(|line| line.contains("ngspice-"))
            .unwrap_or("ngspice")
    );
    let cases = [
        ("two-section ladder", ladder(2, &[1, 2]), true),
        ("eight-section ladder", ladder(8, &[4, 8]), true),
        ("branched tree", branched(), true),
        ("uneven load", uneven(), true),
        (
            "16-section ladder from its first node",
            ladder(16, &[1, 16]),
            false,
        ),
    ];
    for (index, (name, circuit, bounded)) in cases.iter().enumerate() {
        let net = &parse(&net_text(circuit)).unwrap().nets[0];
        let delays = net.two_moment_delays_ps(pin_caps(circuit)).unwrap();
        let elmore = delays
            .values()
            .map(|delay| delay.elmore_ps)
            .fold(0., f64::max);
        let output = run_ngspice(
            &ngspice,
            &dir.0,
            &format!("case{index}.cir"),
            &deck(name, circuit, elmore),
        );
        for k in &circuit.loads {
            let delay = &delays[&format!("n{k}")];
            let sim_delay = measurement(&output, &format!("d{k}")) * 1e12;
            let sim_slew = measurement(&output, &format!("s{k}")) * 1e12;
            let delay_error = delay.delay_ps / sim_delay - 1.;
            let slew_error = delay.slew_ps / sim_slew - 1.;
            println!(
                "{name}, n{k}: delay {:.4} ps against {sim_delay:.4} ps ({:+.2} %); \
                 slew {:.4} ps against {sim_slew:.4} ps ({:+.2} %)",
                delay.delay_ps,
                100. * delay_error,
                delay.slew_ps,
                100. * slew_error
            );
            let lower = (delay.elmore_ps - delay.slew_ps / LN_9).max(0.);
            let slack = 1e-3 * delay.elmore_ps;
            assert!(
                sim_delay >= lower - slack,
                "{name}, n{k}: simulated delay {sim_delay} is below the lower bound {lower}"
            );
            assert!(
                sim_delay <= delay.elmore_ps * (1. + 1e-3),
                "{name}, n{k}: simulated delay {sim_delay} exceeds the Elmore delay {}",
                delay.elmore_ps
            );
            if *bounded {
                assert!(
                    delay_error.abs() <= DELAY_ERROR_BOUND,
                    "{name}, n{k}: delay error {delay_error:+.2} exceeds {DELAY_ERROR_BOUND}"
                );
                assert!(
                    slew_error.abs() <= SLEW_ERROR_BOUND,
                    "{name}, n{k}: slew error {slew_error:+.2} exceeds {SLEW_ERROR_BOUND}"
                );
            }
        }
    }
}

// The voltage of a single RC section of time constant 1 behind a linear ramp
// from 0 to 1 in the time `ramp`, in closed form.
fn section_voltage(t: f64, ramp: f64) -> f64 {
    if ramp == 0. {
        -(-t).exp_m1()
    } else if t <= ramp {
        (t + (-t).exp_m1()) / ramp
    } else {
        1. + (-(t - ramp)).exp() * (-ramp).exp_m1() / ramp
    }
}

// When that voltage crosses `level`, by bisection.
fn section_crossing(level: f64, ramp: f64) -> f64 {
    let (mut low, mut high) = (0., ramp + 50.);
    for _ in 0..200 {
        let middle = 0.5 * (low + high);
        if section_voltage(middle, ramp) < level {
            low = middle;
        } else {
            high = middle;
        }
    }
    0.5 * (low + high)
}

fn single_section() -> TreeDelay {
    let net = &parse(&net_text(&ladder(1, &[1]))).unwrap().nets[0];
    net.two_moment_delays_ps(|_| 0.).unwrap()["n1"]
}

#[test]
fn a_single_section_behind_a_ramp_is_its_closed_form() {
    let section = single_section();
    // 1 kΩ and 10 fF.
    let tau = 10.;
    let close = |actual: f64, expected: f64, what: &str| {
        assert!(
            (actual / expected - 1.).abs() < 1e-9,
            "{what}: {actual} against {expected}"
        );
    };
    let mut ramps: Vec<f64> = (0..=80)
        .map(|step| 0.01 * 10_f64.powf(f64::from(step) / 20.))
        .collect();
    ramps.extend([0.5, 1., 1.6, 3.]);
    for ramp in ramps {
        for (lower, upper) in [(0.1, 0.9), (0.2, 0.8), (0.3, 0.8), (0.05, 0.45)] {
            let response = section.ramp_response(ramp * tau, lower, upper).unwrap();
            let delay = section_crossing(0.5, ramp) - ramp / 2.;
            let transition = section_crossing(upper, ramp) - section_crossing(lower, ramp);
            let what = format!("ramp {ramp} tau, {lower} to {upper}");
            close(response.delay_ps, delay * tau, &what);
            close(response.transition_ps, transition * tau, &what);
        }
    }
    // The value at one time constant.
    let response = section.ramp_response(tau, 0.1, 0.9).unwrap();
    assert!((response.delay_ps / tau - 0.7345).abs() < 5e-5);
}

#[test]
fn a_ramp_response_goes_from_the_step_estimates_to_the_elmore_delay() {
    let net = &parse(&net_text(&branched())).unwrap().nets[0];
    for load in net.two_moment_delays_ps(|_| 0.).unwrap().values() {
        // A ramp of no length is the step model: 10–90 % is its slew, and any
        // other pair of levels is that of one section with that slew.
        let step = load.ramp_response(0., 0.1, 0.9).unwrap();
        assert_eq!(step.delay_ps, load.delay_ps);
        assert!((step.transition_ps / load.slew_ps - 1.).abs() < 1e-12);
        let narrow = load.ramp_response(0., 0.2, 0.8).unwrap();
        assert!((narrow.transition_ps / load.slew_ps - 4_f64.ln() / LN_9).abs() < 1e-12);
        let short = load.ramp_response(1e-9, 0.1, 0.9).unwrap();
        assert!((short.delay_ps / step.delay_ps - 1.).abs() < 1e-9);
        assert!((short.transition_ps / step.transition_ps - 1.).abs() < 1e-9);

        let mut before = step.delay_ps;
        for ramp in [0.1, 1., 10., 100., 1e3, 1e4] {
            let delay = load.ramp_response(ramp, 0.2, 0.8).unwrap().delay_ps;
            assert!(
                delay >= before && delay <= load.elmore_ps,
                "{ramp}: {delay}"
            );
            before = delay;
        }
        for ramp in [1e9, 1e300, f64::MAX] {
            let slow = load.ramp_response(ramp, 0.2, 0.8).unwrap();
            assert!((slow.delay_ps / load.elmore_ps - 1.).abs() < 1e-6);
            assert!((slow.transition_ps / (0.6 * ramp) - 1.).abs() < 1e-6);
        }
    }

    // Without a time constant the driver's edge arrives as it is.
    let none = TreeDelay {
        elmore_ps: 0.,
        delay_ps: 0.,
        slew_ps: 0.,
    };
    for ramp in [0., 5.] {
        let response = none.ramp_response(ramp, 0.2, 0.8).unwrap();
        assert_eq!(response.delay_ps, 0.);
        assert!((response.transition_ps - 0.6 * ramp).abs() < 1e-12);
    }
}

#[test]
fn a_ramp_response_refuses_what_is_no_ramp_and_no_pair_of_levels() {
    let section = single_section();
    for (ramp, lower, upper) in [
        (-1., 0.2, 0.8),
        (f64::NAN, 0.2, 0.8),
        (f64::INFINITY, 0.2, 0.8),
        (1., 0., 0.8),
        (1., 0.2, 1.),
        (1., 0.8, 0.2),
        (1., 0.5, 0.5),
        (1., f64::NAN, 0.8),
    ] {
        assert_eq!(section.ramp_response(ramp, lower, upper), None);
    }
}

// A trunk of two 800 Ω sections, then a stub of 100 Ω and a branch of two
// 200 Ω sections. `n1` is on the trunk next to the driver, `n3` ends the stub
// and `n5` the branch.
fn trunk_dominated() -> Circuit {
    Circuit {
        parent: vec![0, 0, 1, 2, 2, 4],
        resistor: vec![0., 800., 800., 100., 200., 200.],
        cap: vec![0., 5., 5., 3., 5., 8.],
        coupling: vec![],
        pin: vec![0.; 6],
        loads: vec![1, 3, 5],
    }
}

// The deck of `circuit` behind a ramp of `ramp_ps` over the whole swing, with
// the delay and the 20–80 % transition of each load.
fn ramp_deck(circuit: &Circuit, ramp_ps: f64, elmore_ps: f64) -> String {
    let stop = ramp_ps + 10. * elmore_ps;
    let step = stop / 40_000.;
    let mut text = format!("* ramp\nVramp src 0 PWL(0 0 {ramp_ps}p 1 {stop}p 1)\n");
    for k in 1..circuit.parent.len() {
        let from = if circuit.parent[k] == 0 {
            "src".to_owned()
        } else {
            format!("n{}", circuit.parent[k])
        };
        text.push_str(&format!("R{k} {from} n{k} {}\n", circuit.resistor[k]));
        text.push_str(&format!("C{k} n{k} 0 {}f\n", circuit.cap[k]));
    }
    text.push_str(".option reltol=1e-7 abstol=1e-22 vntol=1e-12 chgtol=1e-28\n");
    text.push_str(&format!(".tran {step}p {stop}p\n"));
    for k in &circuit.loads {
        text.push_str(&format!(
            ".meas tran d{k} TRIG v(src) VAL=0.5 RISE=1 TARG v(n{k}) VAL=0.5 RISE=1\n\
             .meas tran s{k} TRIG v(n{k}) VAL=0.2 RISE=1 TARG v(n{k}) VAL=0.8 RISE=1\n"
        ));
    }
    text.push_str(".end\n");
    text
}

// The widest delay and transition errors of the ramp model at the loads of
// `trunk_dominated`, at the end of the stub and of the branch and on the trunk.
const RAMP_END_DELAY_BOUND: f64 = 0.01;
const RAMP_END_SLEW_BOUND: f64 = 0.01;
const RAMP_NEAR_DELAY_BOUND: f64 = 0.65;
const RAMP_NEAR_SLEW_BOUND: f64 = 0.30;

#[test]
fn ngspice_ramp_responses_of_a_trunk_dominated_tree_stay_within_the_stated_bounds() {
    let caller = std::env::current_dir().unwrap();
    let Some((ngspice, version)) =
        std::env::var_os("PATH").and_then(|path| ngspice_on_path(&caller, &path))
    else {
        no_ngspice("the ramp estimates were not compared with a simulation");
        return;
    };
    let dir = ScratchDir::new_in(&std::env::temp_dir());
    let banner = String::from_utf8_lossy(&version.stdout);
    println!(
        "{}",
        banner
            .lines()
            .find(|line| line.contains("ngspice-"))
            .unwrap_or("ngspice")
    );
    let circuit = trunk_dominated();
    let net = &parse(&net_text(&circuit)).unwrap().nets[0];
    let delays = net.two_moment_delays_ps(pin_caps(&circuit)).unwrap();
    let elmore = delays["n5"].elmore_ps;
    for (index, ratio) in [0.3, 1., 3.].into_iter().enumerate() {
        let ramp = ratio * elmore;
        let output = run_ngspice(
            &ngspice,
            &dir.0,
            &format!("ramp{index}.cir"),
            &ramp_deck(&circuit, ramp, elmore),
        );
        for k in &circuit.loads {
            let load = &delays[&format!("n{k}")];
            let model = load.ramp_response(ramp, 0.2, 0.8).unwrap();
            let sim_delay = measurement(&output, &format!("d{k}")) * 1e12;
            let sim_slew = measurement(&output, &format!("s{k}")) * 1e12;
            let delay_error = model.delay_ps / sim_delay - 1.;
            let slew_error = model.transition_ps / sim_slew - 1.;
            println!(
                "ramp {ramp:.4} ps, n{k}: delay {:.4} ps against {sim_delay:.4} ps ({:+.2} %), \
                 step {:.4}, Elmore {:.4}; slew {:.4} ps against {sim_slew:.4} ps ({:+.2} %)",
                model.delay_ps,
                100. * delay_error,
                load.delay_ps,
                load.elmore_ps,
                model.transition_ps,
                100. * slew_error
            );
            let (delay_bound, slew_bound) = if *k == 1 {
                (RAMP_NEAR_DELAY_BOUND, RAMP_NEAR_SLEW_BOUND)
            } else {
                (RAMP_END_DELAY_BOUND, RAMP_END_SLEW_BOUND)
            };
            assert!(
                delay_error.abs() <= delay_bound,
                "n{k}: delay error {delay_error:+.4}"
            );
            assert!(
                slew_error.abs() <= slew_bound,
                "n{k}: slew error {slew_error:+.4}"
            );
        }
    }
}
