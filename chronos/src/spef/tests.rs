use super::*;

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
fn public_elmore_matches_equivalent_node_spellings() {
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
