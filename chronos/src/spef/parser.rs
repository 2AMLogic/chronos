use std::collections::{BTreeMap, HashSet};

use super::records::{Record, Records, Word};
use super::{
    Capacitor, Connection, ConnectionKind, Direction, Header, Net, ParseError, Resistor, Scale,
    Skipped, Spef,
};
use crate::liberty::{units, Quantity, Span};

/// Reads the header, the optional name map and ports list, and distributed
/// nets, skipping the sections without a model. Every diagnostic refers to the
/// original source, before unit or name expansion.
pub fn parse(src: &str) -> Result<Spef, ParseError> {
    let mut rows = Records::new(src);
    let (header, mut next) = read_header(&mut rows)?;
    let mut spef = Spef {
        header,
        name_map: BTreeMap::new(),
        nets: Vec::new(),
        skipped: Vec::new(),
    };
    next = skip_sections(&mut rows, next, &mut spef.skipped)?;
    if let Some(map) = next.take_if(|row| row.key.text == "*NAME_MAP") {
        map.fields::<0>()?;
        next = rows.next()?;
        while let Some(row) = &next {
            let Some(id) = row.key.text.strip_prefix('*').and_then(index) else {
                break;
            };
            let [name] = row.fields()?;
            if name.text.is_empty() {
                return Err(name.error("empty name-map entry"));
            }
            if spef.name_map.insert(id, name.text.into()).is_some() {
                return Err(row.key.error("duplicate name-map key"));
            }
            next = rows.next()?;
        }
    }
    next = skip_sections(&mut rows, next, &mut spef.skipped)?;
    if let Some(ports) = next.take_if(|row| row.key.text == "*PORTS") {
        ports.fields::<0>()?;
        next = rows.next()?;
        while let Some(row) = &next {
            if is_keyword(row.key.text) {
                break;
            }
            // Net membership and direction for timing come from *CONN.
            connection(&spef, ConnectionKind::Port, row.key, &row.args)?;
            next = rows.next()?;
        }
    }

    let mut net_names = HashSet::new();
    while let Some(row) = next {
        let key = row.key;
        if key.text != "*D_NET" {
            if is_skipped_section(key.text) {
                next = skip_sections(&mut rows, Some(row), &mut spef.skipped)?;
            } else if is_skipped_net(key.text) {
                spef.skipped.push(Skipped {
                    name: key.text.into(),
                    span: skip_net(&mut rows, key)?,
                });
                next = rows.next()?;
            } else {
                return Err(key.error("expected *D_NET"));
            }
            continue;
        }
        let [name, total] = row.fields()?;
        let name_text = spef.name(name)?;
        if !net_names.insert(name_text.clone()) {
            return Err(name.error("duplicate distributed net"));
        }
        let net = read_net(
            &mut rows,
            &spef,
            name_text,
            value(total, spef.header.capacitance)?,
        )?;
        spef.nets.push(net);
        next = rows.next()?;
    }
    Ok(spef)
}

fn skip_sections<'a>(
    rows: &mut Records<'a>,
    mut next: Option<Record<'a>>,
    skipped: &mut Vec<Skipped>,
) -> Result<Option<Record<'a>>, ParseError> {
    let end = |row: &Record<'_>| row.args.last().unwrap_or(&row.key).span.end;
    loop {
        let (key, mut span_end) = match &next {
            Some(row) if is_skipped_section(row.key.text) => (row.key, end(row)),
            _ => break,
        };
        next = rows.next()?;
        while let Some(entry) = &next {
            if is_keyword(entry.key.text) {
                break;
            }
            span_end = end(entry);
            next = rows.next()?;
        }
        skipped.push(Skipped {
            name: key.text.into(),
            span: Span::new(key.span.start, span_end),
        });
    }
    Ok(next)
}

fn is_skipped_section(text: &str) -> bool {
    matches!(
        text,
        "*POWER_NETS" | "*GROUND_NETS" | "*PHYSICAL_PORTS" | "*DEFINE" | "*PDEFINE"
    )
}

fn is_skipped_net(text: &str) -> bool {
    matches!(text, "*R_NET" | "*D_PNET" | "*R_PNET")
}

fn is_keyword(text: &str) -> bool {
    text.strip_prefix('*')
        .is_some_and(|rest| rest.starts_with(|c: char| !c.is_ascii_digit()))
}

fn skip_net(rows: &mut Records<'_>, key: Word<'_>) -> Result<Span, ParseError> {
    while let Some(row) = rows.next()? {
        if row.key.text == "*END" {
            row.fields::<0>()?;
            return Ok(Span::new(key.span.start, row.key.span.end));
        }
        if row.key.text == "*D_NET" || is_skipped_net(row.key.text) {
            return Err(row.key.error(format!("missing *END for {}", key.text)));
        }
    }
    Err(ParseError::new(
        rows.eof(),
        format!("missing *END for {}", key.text),
    ))
}

fn read_header<'a>(rows: &mut Records<'a>) -> Result<(Header, Option<Record<'a>>), ParseError> {
    let first = rows
        .next()?
        .ok_or_else(|| ParseError::new(rows.eof(), "expected *SPEF"))?;
    if first.key.text != "*SPEF" {
        return Err(first.key.error("expected *SPEF"));
    }
    let [version] = first.fields()?;
    let mut fields = BTreeMap::new();
    let next = loop {
        let Some(row) = rows.next()? else { break None };
        match row.key.text {
            "*DESIGN" | "*DIVIDER" | "*DELIMITER" | "*BUS_DELIMITER" | "*T_UNIT" | "*C_UNIT"
            | "*R_UNIT" | "*L_UNIT" => {
                let key = row.key;
                if fields.insert(key.text, row).is_some() {
                    return Err(key.error("duplicate header field"));
                }
            }
            "*DATE" | "*VENDOR" | "*PROGRAM" | "*VERSION" | "*DESIGN_FLOW" => {}
            _ => break Some(row),
        }
    };
    let end = next
        .as_ref()
        .map_or_else(|| rows.eof(), |r| Span::at(r.key.span.start));
    let field = |key| {
        fields
            .get(key)
            .ok_or_else(|| ParseError::new(end, format!("missing {key} header")))
    };
    let [design] = field("*DESIGN")?.fields()?;
    let [divider] = field("*DIVIDER")?.fields()?;
    let [delimiter] = field("*DELIMITER")?.fields()?;
    let bus = field("*BUS_DELIMITER")?;
    let bus_delimiter = match bus.args.as_slice() {
        [left, right] => (character(*left)?, Some(character(*right)?)),
        [both] => {
            let mut chars = both.text.chars();
            let left = chars
                .next()
                .ok_or_else(|| both.error("expected bus delimiter"))?;
            let right = chars.next();
            if chars.next().is_some() {
                return Err(both.error("expected one or two bus delimiter characters"));
            }
            (left, right)
        }
        _ => return Err(bus.key.error("expected bus delimiters")),
    };
    let header = Header {
        version: version.text.into(),
        design: design.text.into(),
        divider: character(divider)?,
        delimiter: character(delimiter)?,
        bus_delimiter,
        time: scale(field("*T_UNIT")?, Some(Quantity::Time))?,
        capacitance: scale(field("*C_UNIT")?, Some(Quantity::Capacitance))?,
        resistance: scale(field("*R_UNIT")?, Some(Quantity::Resistance))?,
        inductance: scale(field("*L_UNIT")?, None)?,
    };
    Ok((header, next))
}

fn character(word: Word<'_>) -> Result<char, ParseError> {
    let mut chars = word.text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Ok(c),
        _ => Err(word.error("expected one delimiter character")),
    }
}

fn scale(row: &Record<'_>, quantity: Option<Quantity>) -> Result<Scale, ParseError> {
    let [number, unit] = row.fields()?;
    let result = match quantity {
        Some(q) => units::pair(number.text, unit.text, q),
        None => units::inductance_pair(number.text, unit.text),
    };
    result.map_err(|part| match part {
        units::UnitPart::Number => number.error("expected a positive finite unit multiplier"),
        units::UnitPart::Unit => unit.error(format!("invalid unit for {}", row.key.text)),
    })
}

fn value(word: Word<'_>, scale: Scale) -> Result<f64, ParseError> {
    scale
        .apply(word.text)
        .filter(|n| *n >= 0.0)
        .ok_or_else(|| word.error("expected a finite nonnegative scalar value"))
}

fn index(text: &str) -> Option<u64> {
    text.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| text.parse().ok())
        .flatten()
}

impl Spef {
    /// Substitute a mapped component at the start of a name or immediately
    /// after an unescaped separator. Never rescan text supplied by the map.
    fn name(&self, word: Word<'_>) -> Result<String, ParseError> {
        if word.text.is_empty() {
            return Err(word.error("expected node name"));
        }
        let mut expanded = String::with_capacity(word.text.len());
        let mut rest = word.text;
        let mut component_start = true;
        while let Some(c) = rest.chars().next() {
            rest = &rest[c.len_utf8()..];
            if c == '*' && component_start {
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                let id = index(&rest[..digits])
                    .ok_or_else(|| word.error("expected numeric name-map reference"))?;
                let mapped = self
                    .name_map
                    .get(&id)
                    .ok_or_else(|| word.error(format!("undefined name-map reference *{id}")))?;
                rest = &rest[digits..];
                if let Some(suffix) = rest.chars().next() {
                    if suffix != self.header.delimiter
                        && suffix != self.header.divider
                        && suffix != self.header.bus_delimiter.0
                        && suffix != '\\'
                    {
                        return Err(word.error("expected a separator after the name-map reference"));
                    }
                }
                expanded.push_str(mapped);
            } else {
                expanded.push(c);
                if c == '\\' {
                    if let Some(literal) = rest.chars().next() {
                        expanded.push(literal);
                        rest = &rest[literal.len_utf8()..];
                    }
                }
            }
            component_start = c == self.header.delimiter || c == self.header.divider;
        }
        Ok(expanded)
    }
}

#[derive(PartialEq, PartialOrd)]
enum Section {
    Start,
    Conn,
    Cap,
    Res,
}

fn read_net(
    rows: &mut Records<'_>,
    spef: &Spef,
    name: String,
    declared_cap_ff: f64,
) -> Result<Net, ParseError> {
    let mut net = Net {
        delimiters: (&spef.header).into(),
        name,
        declared_cap_ff,
        connections: Vec::new(),
        capacitors: Vec::new(),
        resistors: Vec::new(),
    };
    let mut section = Section::Start;
    let mut pins = HashSet::new();
    while let Some(row) = rows.next()? {
        match row.key.text {
            "*CONN" | "*CAP" | "*RES" => {
                row.fields::<0>()?;
                let next = match row.key.text {
                    "*CONN" => Section::Conn,
                    "*CAP" => Section::Cap,
                    _ => Section::Res,
                };
                if next <= section {
                    return Err(row.key.error("duplicate or out-of-order net section"));
                }
                section = next;
            }
            "*END" => {
                row.fields::<0>()?;
                if !net.total_cap_ff().is_finite() {
                    return Err(row.key.error("extracted net capacitance overflow"));
                }
                return Ok(net);
            }
            "*P" | "*I" if section == Section::Conn => {
                let (name, attrs) = row
                    .args
                    .split_first()
                    .ok_or_else(|| row.key.error("expected connection node"))?;
                let kind = if row.key.text == "*P" {
                    ConnectionKind::Port
                } else {
                    ConnectionKind::InstancePin
                };
                let pin = connection(spef, kind, *name, attrs)?;
                if !pins.insert(pin.node.clone()) {
                    return Err(name.error("duplicate net connection"));
                }
                net.connections.push(pin);
            }
            _ if index(row.key.text).is_some() && section == Section::Cap => {
                let (node, other, cap) = match row.args.as_slice() {
                    [node, cap] => (*node, None, *cap),
                    [node, other, cap] => (*node, Some(spef.name(*other)?), *cap),
                    _ => {
                        return Err(row
                            .key
                            .error("expected one or two capacitor terminals and a capacitance"))
                    }
                };
                net.capacitors.push(Capacitor {
                    node: spef.name(node)?,
                    other,
                    cap_ff: value(cap, spef.header.capacitance)?,
                });
            }
            _ if index(row.key.text).is_some() && section == Section::Res => {
                let [from, to, r] = row.fields()?;
                net.resistors.push(Resistor {
                    from: spef.name(from)?,
                    to: spef.name(to)?,
                    ohms: value(r, spef.header.resistance)?,
                });
            }
            _ => return Err(row.key.error("unexpected record in distributed net")),
        }
    }
    Err(ParseError::new(
        rows.eof(),
        format!("missing *END for net {}", net.name),
    ))
}

fn connection(
    spef: &Spef,
    kind: ConnectionKind,
    name: Word<'_>,
    args: &[Word<'_>],
) -> Result<Connection, ParseError> {
    let (dir, mut attrs) = args
        .split_first()
        .ok_or_else(|| name.error("missing connection direction"))?;
    let direction = match dir.text {
        "I" => Direction::Input,
        "O" => Direction::Output,
        "B" => Direction::Inout,
        _ => return Err(dir.error("expected connection direction I, O or B")),
    };
    let mut pin = Connection {
        node: spef.name(name)?,
        kind,
        direction,
        load_ff: None,
        slew_ps: None,
    };
    while let Some((flag, values)) = attrs.split_first() {
        attrs = match (flag.text, values) {
            ("*L", [load, tail @ ..]) => {
                pin.load_ff = Some(value(*load, spef.header.capacitance)?);
                tail
            }
            ("*S", [rise, fall, tail @ ..]) => {
                pin.slew_ps = Some([
                    value(*rise, spef.header.time)?,
                    value(*fall, spef.header.time)?,
                ]);
                tail
            }
            ("*C", [x, y, tail @ ..]) => {
                for coord in [x, y] {
                    if !coord.text.parse::<f64>().is_ok_and(f64::is_finite) {
                        return Err(coord.error("expected finite coordinate"));
                    }
                }
                tail
            }
            ("*D", [cell, tail @ ..]) => {
                spef.name(*cell)?;
                tail
            }
            _ => return Err(flag.error("unknown or incomplete connection attribute")),
        };
    }
    Ok(pin)
}
