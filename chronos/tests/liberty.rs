//! The `chronos::liberty` front end against the Liberty fixtures in
//! `tests/fixtures/liberty`.
//!
//! Positions are checked against `line_col` and `offset_of`, which locate
//! text by counting from the start of the fixture, and statement counts
//! against `structural_counts`, which finds every `;` and `{` outside strings
//! and comments on its own — so none of these tests take the parser's word.

use std::error::Error;
use std::fs;
use std::path::Path;

use chronos::liberty::{parse, Attr, ComplexAttr, Group, Item, Pos, Span, Value, ValueKind};

type R<T> = Result<T, Box<dyn Error>>;

const SYNTHETIC: &str = "synthetic_multi_cell_nldm.lib";
const IHP_EXCERPT: &str = "ihp_sg13g2_buf_1_excerpt.lib";

fn fixture(name: &str) -> R<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/liberty")
        .join(name);
    Ok(fs::read_to_string(&path)?)
}

fn group<'a>(items: &'a [Item<'a>], name: &str) -> R<&'a Group<'a>> {
    items
        .iter()
        .find_map(|item| match item {
            Item::Group(group) if group.name == name => Some(group),
            _ => None,
        })
        .ok_or_else(|| format!("no group named {name:?}").into())
}

fn groups<'a>(items: &'a [Item<'a>], name: &str) -> Vec<&'a Group<'a>> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Group(group) if group.name == name => Some(group),
            _ => None,
        })
        .collect()
}

/// The `pin` group named by its argument.
fn pin<'a>(items: &'a [Item<'a>], name: &str) -> R<&'a Group<'a>> {
    groups(items, "pin")
        .into_iter()
        .find(|pin| pin.args.len() == 1 && pin.args[0].text == name)
        .ok_or_else(|| format!("no pin named {name:?}").into())
}

fn attr<'a>(items: &'a [Item<'a>], name: &str) -> R<&'a Attr<'a>> {
    items
        .iter()
        .find_map(|item| match item {
            Item::Attr(attr) if attr.name == name => Some(attr),
            _ => None,
        })
        .ok_or_else(|| format!("no simple attribute named {name:?}").into())
}

fn complex_attr<'a>(items: &'a [Item<'a>], name: &str) -> R<&'a ComplexAttr<'a>> {
    items
        .iter()
        .find_map(|item| match item {
            Item::ComplexAttr(attr) if attr.name == name => Some(attr),
            _ => None,
        })
        .ok_or_else(|| format!("no complex attribute named {name:?}").into())
}

fn texts<'a>(values: &'a [Value<'a>]) -> Vec<&'a str> {
    values.iter().map(|value| value.text).collect()
}

/// The 1-based line and column of a byte offset.
fn line_col(src: &str, offset: usize) -> (usize, usize) {
    let before = &src[..offset];
    let line = before.matches('\n').count() + 1;
    let last_line = before.rsplit_once('\n').map_or(before, |(_, last)| last);
    (line, last_line.chars().count() + 1)
}

/// The position of a byte offset: line, column and offset together.
fn pos_at(src: &str, offset: usize) -> Pos {
    let (line, col) = line_col(src, offset);
    Pos { line, col, offset }
}

/// The byte offset of the `n`th (0-based) occurrence of `text`.
fn offset_of(src: &str, text: &str, n: usize) -> R<usize> {
    src.match_indices(text)
        .map(|(offset, _)| offset)
        .nth(n)
        .ok_or_else(|| format!("no occurrence #{n} of {text:?}").into())
}

/// The position of the `n`th (0-based) occurrence of `text`.
fn pos_of(src: &str, text: &str, n: usize) -> R<Pos> {
    Ok(pos_at(src, offset_of(src, text, n)?))
}

/// Asserts that `span` covers exactly the `n`th occurrence of `expected`.
fn covers(src: &str, span: Span, expected: &str, n: usize) -> R<()> {
    let start = offset_of(src, expected, n)?;
    assert_eq!(
        span.start.offset, start,
        "span {span:?} does not start at {expected:?}"
    );
    assert_eq!(
        span.end.offset,
        start + expected.len(),
        "span {span:?} does not end at {expected:?}"
    );
    assert_eq!((span.start.line, span.start.col), line_col(src, start));
    Ok(())
}

/// Counts of each statement kind, filled by `walk`.
#[derive(Debug, Default)]
struct Census {
    attrs: usize,
    complex_attrs: usize,
    groups: usize,
}

/// Checks every node of a parsed tree against the source it claims to cover.
fn walk(src: &str, items: &[Item<'_>], parent: Option<Span>, census: &mut Census) -> R<()> {
    let mut previous_end = 0;
    for item in items {
        let span = item.span();
        let text = src
            .get(span.start.offset..span.end.offset)
            .ok_or("statement span outside the source")?;
        let mut values = Vec::new();
        let (name, name_span, children, terminator): (&str, Span, &[Item<'_>], &str) = match item {
            Item::Attr(attr) => {
                census.attrs += 1;
                values.push(attr.value);
                (attr.name, attr.name_span, &[], ";")
            }
            Item::ComplexAttr(attr) => {
                census.complex_attrs += 1;
                values.extend(attr.values.iter().copied());
                (attr.name, attr.name_span, &[], ";")
            }
            Item::Group(group) => {
                census.groups += 1;
                values.extend(group.args.iter().copied());
                (group.name, group.name_span, &group.items[..], "}")
            }
        };
        assert_eq!(name_span.start, span.start, "{text:?}");
        assert_eq!(
            src.get(name_span.start.offset..name_span.end.offset),
            Some(name)
        );
        assert!(text.starts_with(name), "{text:?}");
        assert!(text.ends_with(terminator), "{text:?}");
        assert!(
            span.start.offset >= previous_end,
            "items out of order at {text:?}"
        );
        previous_end = span.end.offset;
        if let Some(parent) = parent {
            assert!(span.start.offset >= parent.start.offset, "{text:?}");
            assert!(span.end.offset <= parent.end.offset, "{text:?}");
        }
        for value in &values {
            assert_eq!(
                src.get(value.span.start.offset..value.span.end.offset),
                Some(value.text)
            );
            assert!(value.span.start.offset >= span.start.offset, "{text:?}");
            assert!(value.span.end.offset <= span.end.offset, "{text:?}");
        }
        walk(src, children, Some(span), census)?;
    }
    Ok(())
}

/// Counts the `;` and `{` that sit outside strings and comments.
fn structural_counts(src: &str) -> (usize, usize) {
    let (mut semis, mut braces) = (0, 0);
    let bytes = src.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes.get(i) {
            Some(b'/') if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                i += 2;
            }
            Some(b'/') if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            Some(b'"') => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += usize::from(bytes[i] == b'\\') + 1;
                }
                i += 1;
            }
            Some(b';') => {
                semis += 1;
                i += 1;
            }
            Some(b'{') => {
                braces += 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    (semis, braces)
}

#[test]
fn synthetic_fixture_parses_into_a_lossless_tree() -> R<()> {
    let src = fixture(SYNTHETIC)?;
    let file = parse(&src)?;
    assert_eq!(file.span.start, Pos::START);
    assert_eq!(file.span.end.offset, src.len());

    let items = file.items.as_slice();
    assert_eq!(items.len(), 1);
    let library = group(items, "library")?;
    assert_eq!(library.span.start.offset, offset_of(&src, "library", 0)?);
    assert_eq!(&src[library.span.end.offset..], "\n");

    let [name] = library.args.as_slice() else {
        return Err("the library group should have exactly one argument".into());
    };
    assert_eq!(
        (name.kind, name.text, name.unquoted()),
        (
            ValueKind::String,
            "\"chronos_synthetic_nldm\"",
            "chronos_synthetic_nldm"
        )
    );
    covers(&src, name.span, "\"chronos_synthetic_nldm\"", 0)?;

    let time_unit = attr(&library.items, "time_unit")?;
    assert_eq!(time_unit.value.text, "\"1ns\"");
    assert_eq!(time_unit.value.unquoted(), "1ns");
    covers(&src, time_unit.span, "time_unit : \"1ns\";", 0)?;
    assert_eq!(
        attr(&library.items, "delay_model")?.value.text,
        "\"table_lookup\""
    );
    assert_eq!(attr(&library.items, "nom_voltage")?.value.text, "1.2");

    let cap = complex_attr(&library.items, "capacitive_load_unit")?;
    assert_eq!(texts(&cap.values), ["1.0", "pf"]);
    assert!(cap.values.iter().all(|value| value.kind == ValueKind::Word));
    covers(&src, cap.span, "capacitive_load_unit ( 1.0, pf );", 0)?;

    let cells = groups(&library.items, "cell");
    assert_eq!(
        cells
            .iter()
            .map(|cell| texts(&cell.args))
            .collect::<Vec<_>>(),
        [["inv_1"], ["nand2_1"], ["dfr_1"]]
    );
    assert!(cells
        .windows(2)
        .all(|pair| pair[0].span.start.offset < pair[1].span.start.offset));
    assert_eq!(groups(&library.items, "lu_table_template").len(), 2);
    let inv = cells.first().ok_or("no inv_1")?;

    let dont_touch = attr(&inv.items, "dont_touch")?;
    assert_eq!(
        (dont_touch.value.kind, dont_touch.value.text),
        (ValueKind::Word, "true")
    );
    let leakage = group(&inv.items, "leakage_power")?;
    assert!(leakage.args.is_empty());
    assert_eq!(attr(&leakage.items, "when")?.value.text, "\"!A\"");
    let inv_y = pin(&inv.items, "Y")?;
    assert_eq!(attr(&inv_y.items, "function")?.value.text, "\"A'\"");

    let inv_timing = group(&inv_y.items, "timing")?;
    assert!(inv_timing.args.is_empty());
    let inv_rise = group(&inv_timing.items, "cell_rise")?;
    assert_eq!(texts(&inv_rise.args), ["delay_2x2"]);
    let inv_values = complex_attr(&inv_rise.items, "values")?;
    assert_eq!(
        texts(&inv_values.values),
        ["\"0.0213, 0.0388\"", "\"0.0255, 0.0431\""]
    );
    assert_eq!(inv_values.span.start.line + 3, inv_values.span.end.line);
    covers(&src, inv_values.values[0].span, "\"0.0213, 0.0388\"", 0)?;
    covers(&src, inv_values.values[1].span, "\"0.0255, 0.0431\"", 0)?;
    Ok(())
}

#[test]
fn comments_inside_a_values_list_leave_the_rows_at_their_physical_lines() -> R<()> {
    let src = fixture(SYNTHETIC)?;
    let file = parse(&src)?;
    let library = group(&file.items, "library")?;
    let cells = groups(&library.items, "cell");
    let nand = cells.get(1).ok_or("no nand2_1")?;
    let y = pin(&nand.items, "Y")?;
    assert_eq!(attr(&y.items, "function")?.value.text, "\"!(A&B)\"");

    let timings = groups(&y.items, "timing");
    assert_eq!(timings.len(), 2);
    assert_eq!(attr(&timings[0].items, "related_pin")?.value.text, "\"A\"");
    assert_eq!(attr(&timings[1].items, "related_pin")?.value.text, "\"B\"");

    let first = complex_attr(&group(&timings[0].items, "cell_rise")?.items, "values")?;
    let [row_a, row_b] = first.values.as_slice() else {
        return Err("the first cell_rise table should have two rows".into());
    };
    assert_eq!(
        (row_a.kind, row_b.kind),
        (ValueKind::String, ValueKind::String)
    );
    covers(&src, row_a.span, "\"0.0246, 0.0421\"", 0)?;
    covers(&src, row_b.span, "\"0.0291, 0.0468\"", 0)?;
    let comment = offset_of(&src, "// A line comment before the last row.", 0)?;
    let comment_line = line_col(&src, comment).0;
    assert_eq!(row_a.span.start.line, comment_line - 1);
    assert_eq!(row_b.span.start.line, comment_line + 1);

    let second = complex_attr(&group(&timings[1].items, "cell_rise")?.items, "values")?;
    assert_eq!(
        texts(&second.values),
        ["\"0.0251, 0.0426\"", "\"0.0297, 0.0474\""]
    );
    Ok(())
}

#[test]
fn a_string_continued_over_lines_keeps_its_whole_source_text() -> R<()> {
    let src = fixture(SYNTHETIC)?;
    let file = parse(&src)?;
    let library = group(&file.items, "library")?;
    let cells = groups(&library.items, "cell");
    let dfr = cells.get(2).ok_or("no dfr_1")?;

    let statetable = group(&dfr.items, "statetable")?;
    assert_eq!(texts(&statetable.args), ["\"CLK D RN\"", "\"IQ IQN\""]);
    let value = attr(&statetable.items, "table")?.value;
    assert_eq!(value.kind, ValueKind::String);
    assert_eq!(
        &src[value.span.start.offset..value.span.end.offset],
        value.text
    );
    assert!(value.text.starts_with("\"L - L : L H,\\\n"));
    assert!(value.text.ends_with("- - H : - -\""));
    assert_eq!(value.text.lines().count(), 5);
    assert_eq!(value.span.start.line + 4, value.span.end.line);
    assert_eq!(value.span.start, pos_of(&src, "\"L - L", 0)?);
    let last_row = "- - H : - -\"";
    assert_eq!(
        value.span.end,
        pos_at(&src, offset_of(&src, last_row, 0)? + last_row.len())
    );

    let ff = group(&dfr.items, "ff")?;
    assert_eq!(texts(&ff.args), ["IQ", "IQN"]);
    let setup = group(&pin(&dfr.items, "D")?.items, "timing")?;
    assert_eq!(
        attr(&setup.items, "timing_type")?.value.text,
        "setup_rising"
    );
    let rise = complex_attr(&group(&setup.items, "rise_constraint")?.items, "values")?;
    assert_eq!(texts(&rise.values), ["\"0.071, 0.098\""]);
    Ok(())
}

#[test]
fn ihp_excerpt_parses_into_a_lossless_tree() -> R<()> {
    let src = fixture(IHP_EXCERPT)?;
    assert!(
        src.starts_with("/***"),
        "the licence header stays with the fixture"
    );
    assert!(src.contains("Licensed under the Apache License, Version 2.0"));

    let file = parse(&src)?;
    let items = file.items.as_slice();
    assert_eq!(items.len(), 1);
    let library = group(items, "library")?;
    assert_eq!(texts(&library.args), ["sg13g2_stdcell_typ_1p50V_25C"]);
    assert_eq!(library.span.end.offset, src.len() - 1);
    assert_eq!(attr(&library.items, "time_unit")?.value.text, "\"1ns\"");
    assert_eq!(
        attr(&library.items, "delay_model")?.value.text,
        "table_lookup"
    );
    assert_eq!(
        attr(&library.items, "date")?.value.text,
        "\"$Date: Tue Nov  4 17:16:55 2025 $\""
    );
    assert_eq!(
        texts(&complex_attr(&library.items, "capacitive_load_unit")?.values),
        ["1", "pf"]
    );
    let operating = group(&library.items, "operating_conditions")?;
    assert_eq!(texts(&operating.args), ["sg13g2_stdcell_typ_1p50V_25C"]);
    assert_eq!(attr(&operating.items, "voltage")?.value.text, "1.5");

    let cell = group(&library.items, "cell")?;
    assert_eq!(texts(&cell.args), ["sg13g2_buf_1"]);
    assert_eq!(cell.span.start, pos_of(&src, "cell (sg13g2_buf_1) {", 0)?);
    let cell_close = src.rfind("\n  }").ok_or("no closing brace for the cell")? + "\n  }".len();
    assert_eq!(cell.span.end.offset, cell_close);
    assert!(src[cell.span.end.offset..].starts_with("\n  /* chronos: lines 8195-33782"));
    assert_eq!(attr(&cell.items, "area")?.value.text, "7.2576");
    assert_eq!(attr(&cell.items, "cell_footprint")?.value.text, "\"buf\"");

    let leakage = groups(&cell.items, "leakage_power");
    assert_eq!(leakage.len(), 2);
    assert!(leakage.iter().all(|group| group.args.is_empty()));
    assert_eq!(attr(&leakage[0].items, "value")?.value.text, "310.136");
    assert_eq!(attr(&leakage[1].items, "when")?.value.text, "\"A&X\"");

    let a = pin(&cell.items, "A")?;
    assert_eq!(attr(&a.items, "capacitance")?.value.text, "0.00239619");
    assert_eq!(
        texts(&complex_attr(&a.items, "rise_capacitance_range")?.values),
        ["0.00214362", "0.00266291"]
    );
    let fall_range = complex_attr(&a.items, "fall_capacitance_range")?;
    covers(
        &src,
        fall_range.span,
        "fall_capacitance_range (0.00213272, 0.00254951);",
        0,
    )?;

    let x = pin(&cell.items, "X")?;
    let timing = group(&x.items, "timing")?;
    assert!(timing.args.is_empty());
    assert_eq!(
        attr(&timing.items, "timing_sense")?.value.text,
        "positive_unate"
    );
    for name in [
        "cell_rise",
        "rise_transition",
        "cell_fall",
        "fall_transition",
    ] {
        let table = group(&timing.items, name)?;
        assert_eq!(texts(&table.args), ["TIMING_DELAY_7x7ds1"], "{name}");
        assert_eq!(
            complex_attr(&table.items, "values")?.values.len(),
            7,
            "{name}"
        );
    }
    let cell_rise = complex_attr(&group(&timing.items, "cell_rise")?.items, "values")?;
    covers(
        &src,
        cell_rise.values[0].span,
        "\"0.0356861, 0.0824825, 0.113566, 0.164778, 0.250479, 0.393078, 0.630851\"",
        0,
    )?;
    covers(
        &src,
        cell_rise.values[6].span,
        "\"0.161935, 0.238752, 0.274561, 0.328983, 0.418081, 0.564043, 0.805197\"",
        0,
    )?;
    assert!(cell_rise
        .values
        .iter()
        .all(|value| value.unquoted().split(", ").count() == 7));

    let power = group(&x.items, "internal_power")?;
    assert!(power.args.is_empty());
    assert_eq!(groups(&power.items, "rise_power").len(), 1);
    assert_eq!(groups(&power.items, "fall_power").len(), 1);
    Ok(())
}

#[test]
fn every_node_agrees_with_its_source_text() -> R<()> {
    for name in [SYNTHETIC, IHP_EXCERPT] {
        let src = fixture(name)?;
        let file = parse(&src)?;
        let mut census = Census::default();
        walk(&src, &file.items, None, &mut census)?;

        let (semis, braces) = structural_counts(&src);
        assert_eq!(semis, census.attrs + census.complex_attrs, "{name}");
        assert_eq!(braces, census.groups, "{name}");
        assert!(
            census.groups > 10 && census.attrs > 20,
            "{name}: {census:?}"
        );
    }
    Ok(())
}

#[test]
fn every_truncation_of_a_fixture_parses_or_errors_without_panicking() -> R<()> {
    for name in [SYNTHETIC, IHP_EXCERPT] {
        let src = fixture(name)?;
        assert!(parse(&src).is_ok(), "{name}");

        let (mut whole, mut cut) = (0, 0);
        for (offset, _) in src.char_indices() {
            match parse(&src[..offset]) {
                Ok(file) => {
                    assert!(file.span.end.offset <= offset, "{name}");
                    whole += 1;
                }
                Err(error) => {
                    assert!(error.span.end.offset <= offset, "{name}: {error}");
                    cut += 1;
                }
            }
        }
        assert_eq!(
            whole, 1,
            "{name}: only the text without its final newline parses"
        );
        assert!(cut > 1000, "{name}");

        for needle in ["/*", "library (", "time_unit : \"1", "cell ("] {
            let end = offset_of(&src, needle, 0)? + needle.len();
            assert!(parse(&src[..end]).is_err(), "{name}: cut after {needle:?}");
        }
        assert!(parse("").is_err());
    }
    Ok(())
}
