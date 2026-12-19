//! The reader: the commands of the SDC subset, their flags and their object
//! queries, applied to a [`Constraints`] as they are read.
//!
//! A command is a name, flags with or without a value, and two arguments in
//! order — the number, then the objects it applies to — up to the line break
//! or `;` that ends it. A command of the subset takes no other argument: a
//! flag it does not have, a flag given twice and an argument out of place are
//! errors at the token at fault.
//!
//! The objects come from a query in brackets, resolved at once against the
//! netlist the constraints belong to, or against the clocks defined so far.
//! `[get_ports ...]` and `[get_nets ...]` name net bits by their Verilog
//! spelling ([`BitNet::name`](crate::netlist::BitNet::name)), a bit select going
//! in braces, as in `{d[2]}`;
//! `[all_inputs]` and `[all_outputs]` take the port bits by their direction.
//! A name is matched as written, never as a pattern, and a name that matches
//! nothing is an error at the name. A query for anything else is an unknown
//! command.
//!
//! Nothing here panics on input.

use crate::cursor::Cursor;
use crate::liberty::{Quantity, Span, Units};
use crate::netlist::{BitNet, NetId, Netlist};

use super::lexer::{self, Token, TokenKind};
use super::model::{self, Bound, Clock, Constraints, Delay, Edge, LoadKind};
use super::{SdcError, SdcErrorKind};

/// Reads SDC text into a [`Constraints`], one command at a time.
pub(super) struct Reader<'a, 'n> {
    src: &'a str,
    tokens: Vec<Token<'a>>,
    next: usize,
    units: Units,
    netlist: &'n Netlist<'n>,
}

/// An argument of a command.
enum Arg<'a> {
    /// A flag, as written.
    Flag(Token<'a>),
    /// A bare, quoted or braced word: a number, a name, or the value of a
    /// flag.
    Literal(Token<'a>),
    /// A query in brackets, what it resolved to, and its span from `[` to `]`.
    Query { objects: Objects, span: Span },
}

/// What a query resolved to.
enum Objects {
    /// Net bits, each once, in the order the query names them.
    Nets(Vec<NetId>),
    /// Clocks by name, each once, in the order the query names them.
    Clocks(Vec<String>),
}

impl<'a, 'n> Reader<'a, 'n> {
    /// A reader of `src`, whose numbers are in the units `units`, for
    /// constraints on `netlist`.
    pub(super) fn new(
        src: &'a str,
        units: Units,
        netlist: &'n Netlist<'n>,
    ) -> Result<Self, SdcError> {
        Ok(Self {
            src,
            tokens: lexer::tokenize(src)?,
            next: 0,
            units,
            netlist,
        })
    }

    /// Reads every command of the text into `sdc`.
    pub(super) fn read(&mut self, sdc: &mut Constraints<'n>) -> Result<(), SdcError> {
        loop {
            self.skip_ends();
            if self.at_end() {
                return Ok(());
            }
            let name = self.bump();
            if name.kind != TokenKind::Word {
                return Err(unexpected("a command", name));
            }
            let (args, end) = self.arguments(sdc)?;
            self.apply(sdc, name, args, end)?;
        }
    }

    /// The token to read next, which is the end of input once all others
    /// were read.
    fn peek(&self) -> Token<'a> {
        self.tokens.get(self.next).copied().unwrap_or(Token::END)
    }

    /// Reads the next token, or the end of input again if it was already
    /// reached.
    fn bump(&mut self) -> Token<'a> {
        let token = self.peek();
        if token.kind != TokenKind::Eof {
            self.next += 1;
        }
        token
    }

    fn at_end(&self) -> bool {
        self.peek().kind == TokenKind::Eof
    }

    /// Reads the line breaks and `;` that separate commands.
    fn skip_ends(&mut self) {
        while self.peek().kind == TokenKind::End {
            self.bump();
        }
    }

    /// At this point the preceding token ended the command name or an
    /// argument. A new word needs a separator, but a closing bracket does not.
    fn bump_argument(&mut self, in_query: bool) -> Result<Token<'a>, SdcError> {
        let previous_end = self.tokens[..self.next].last().map(|token| token.span.end);
        let token = self.bump();
        let what = match token.kind {
            TokenKind::LBracket if in_query => "a nested query",
            TokenKind::Word | TokenKind::String | TokenKind::Brace | TokenKind::LBracket
                if previous_end == Some(token.span.start) =>
            {
                "word concatenation"
            }
            _ => return Ok(token),
        };
        Err(SdcError::new(
            token.span,
            SdcErrorKind::Unsupported { what },
        ))
    }

    /// The arguments of a command, and the line break, `;` or end of input
    /// that terminates it.
    fn arguments(&mut self, sdc: &Constraints<'n>) -> Result<(Vec<Arg<'a>>, Token<'a>), SdcError> {
        let mut args = Vec::new();
        let end = loop {
            let token = self.bump_argument(false)?;
            match token.kind {
                TokenKind::Word if is_flag(token.text) => args.push(Arg::Flag(token)),
                TokenKind::Word | TokenKind::String | TokenKind::Brace => {
                    args.push(Arg::Literal(token))
                }
                TokenKind::LBracket => args.push(self.query(token, sdc)?),
                TokenKind::End | TokenKind::Eof => break token,
                TokenKind::RBracket | TokenKind::RBrace => {
                    return Err(unexpected("an argument", token));
                }
            }
        };
        Ok((args, end))
    }

    /// Reads a query from its opening `[`, and resolves it.
    fn query(&mut self, open: Token<'a>, sdc: &Constraints<'n>) -> Result<Arg<'a>, SdcError> {
        self.skip_ends();
        let name = self.bump();
        if name.kind == TokenKind::Eof {
            return Err(unterminated("bracketed query", open, name));
        }
        if name.kind != TokenKind::Word {
            return Err(unexpected("a query, such as get_ports", name));
        }
        let mut args = Vec::new();
        let close = loop {
            let token = self.bump_argument(true)?;
            match token.kind {
                TokenKind::String | TokenKind::Brace => args.push(token),
                TokenKind::Word if is_flag(token.text) => {
                    return Err(unknown_flag(name.text, token));
                }
                TokenKind::Word => args.push(token),
                TokenKind::RBracket => break token,
                TokenKind::End => {
                    self.skip_ends();
                    let token = self.bump();
                    if token.kind != TokenKind::RBracket {
                        return Err(unexpected(
                            format!(
                                "']' closing the query of '{}', whose command is complete",
                                name.text
                            ),
                            token,
                        ));
                    }
                    break token;
                }
                TokenKind::Eof => return Err(unterminated("bracketed query", open, token)),
                TokenKind::LBracket | TokenKind::RBrace => {
                    return Err(unexpected("a name or ']'", token))
                }
            }
        };
        let objects = match name.text {
            "get_ports" | "get_nets" => Objects::Nets(self.nets(name.text, &args, close)?),
            "get_clocks" => Objects::Clocks(self.clocks(&args, close, sdc)?),
            "all_inputs" | "all_outputs" => {
                if let Some(token) = args.first() {
                    return Err(unexpected(
                        format!(
                            "']' closing the query of '{}', which names no object",
                            name.text
                        ),
                        *token,
                    ));
                }
                let fits = if name.text == "all_inputs" {
                    model::is_input
                } else {
                    model::is_output
                };
                Objects::Nets(
                    self.netlist
                        .nets
                        .iter()
                        .enumerate()
                        .filter(|(_, bit)| bit.port.is_some_and(fits))
                        .map(|(net, _)| NetId(net))
                        .collect(),
                )
            }
            _ => return Err(unknown_command(name)),
        };
        Ok(Arg::Query {
            objects,
            span: Span::new(open.span.start, close.span.end),
        })
    }

    /// The net bits that a `get_ports` or `get_nets` query names in `args`.
    fn nets(
        &self,
        query: &str,
        args: &[Token<'a>],
        close: Token<'a>,
    ) -> Result<Vec<NetId>, SdcError> {
        let ports = query == "get_ports";
        let mut nets = Vec::new();
        let mut named = 0;
        for token in args {
            for name in names(token.text) {
                named += 1;
                let span = within(self.src, *token, name);
                let found = self
                    .netlist
                    .nets
                    .iter()
                    .enumerate()
                    .find(|(_, bit)| is_named(bit, name) && (!ports || bit.port.is_some()))
                    .map(|(net, _)| NetId(net));
                let Some(net) = found else {
                    let kind = if ports {
                        SdcErrorKind::UnknownPort {
                            name: name.trim_end().to_owned(),
                        }
                    } else {
                        SdcErrorKind::UnknownNet {
                            name: name.trim_end().to_owned(),
                        }
                    };
                    return Err(SdcError::new(span, kind));
                };
                if !nets.contains(&net) {
                    nets.push(net);
                }
            }
        }
        if named == 0 {
            let expected = if ports { "a port name" } else { "a net name" };
            return Err(unexpected(expected, args.last().copied().unwrap_or(close)));
        }
        Ok(nets)
    }

    /// The clocks that a `get_clocks` query names in `args`, among those
    /// defined so far.
    fn clocks(
        &self,
        args: &[Token<'a>],
        close: Token<'a>,
        sdc: &Constraints<'n>,
    ) -> Result<Vec<String>, SdcError> {
        let mut clocks = Vec::new();
        let mut named = 0;
        for token in args {
            for name in names(token.text) {
                named += 1;
                // Prefer the linked spelling (an escaped scalar ends in a space).
                let clock = sdc
                    .clock(name)
                    .or_else(|| sdc.clock(name.trim_end()))
                    .ok_or_else(|| {
                        SdcError::new(
                            within(self.src, *token, name),
                            SdcErrorKind::UnknownClock {
                                name: name.to_owned(),
                            },
                        )
                    })?;
                if !clocks.contains(&clock.name) {
                    clocks.push(clock.name.clone());
                }
            }
        }
        if named == 0 {
            return Err(unexpected(
                "a clock name",
                args.last().copied().unwrap_or(close),
            ));
        }
        Ok(clocks)
    }

    /// Reads one command once its name is read.
    fn apply(
        &self,
        sdc: &mut Constraints<'n>,
        name: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        match name.text {
            "create_clock" => self.create_clock(sdc, name, args, end),
            "set_propagated_clock" => self.set_propagated_clock(sdc, name, args, end),
            "set_input_delay" | "set_output_delay" | "set_input_transition" | "set_load" => {
                self.constrain(sdc, name, args, end)
            }
            _ => Err(unknown_command(name)),
        }
    }

    /// The value of `flag`: the word after it.
    fn value(
        &self,
        flag: Token<'a>,
        what: &str,
        next: Option<&Arg<'a>>,
        end: Token<'a>,
    ) -> Result<Token<'a>, SdcError> {
        match next {
            Some(Arg::Literal(token)) => Ok(*token),
            Some(Arg::Flag(token)) => Err(unexpected(what, *token)),
            Some(Arg::Query { .. }) => Err(SdcError::new(
                flag.span,
                SdcErrorKind::Unexpected {
                    expected: what.to_owned(),
                    found: format!("a query after {}", flag.text),
                },
            )),
            None => Err(unexpected(what, end)),
        }
    }

    /// `text` as a number of `quantity`, in canonical units.
    fn number(&self, text: &str, quantity: Quantity, span: Span) -> Result<f64, SdcError> {
        let number = is_number(text)
            .then(|| self.units.scale(quantity).apply(text))
            .flatten();
        number.ok_or_else(|| {
            SdcError::new(
                span,
                SdcErrorKind::NotANumber {
                    text: text.to_owned(),
                },
            )
        })
    }

    fn create_clock(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        let mut name: Option<Token<'a>> = None;
        let mut period: Option<Token<'a>> = None;
        let mut waveform: Option<Token<'a>> = None;
        let mut sources: Vec<(NetId, Span)> = Vec::new();
        let mut at = 0;
        while let Some(arg) = args.get(at) {
            match arg {
                Arg::Flag(flag) => {
                    let (slot, value) = match flag.text {
                        "-name" => (&mut name, "a clock name"),
                        "-period" => (&mut period, "a period"),
                        "-waveform" => (&mut waveform, "a waveform"),
                        _ => return Err(unknown_flag(command.text, *flag)),
                    };
                    if slot.is_some() {
                        return Err(duplicate_flag(command.text, *flag));
                    }
                    *slot = Some(self.value(*flag, value, args.get(at + 1), end)?);
                    at += 2;
                }
                Arg::Literal(token) => {
                    return Err(unexpected(
                        "a flag, or a port query such as [get_ports ...]",
                        *token,
                    ));
                }
                Arg::Query { objects, span } => {
                    let Objects::Nets(nets) = objects else {
                        return Err(SdcError::new(
                            *span,
                            SdcErrorKind::Unexpected {
                                expected: "a query for ports, such as [get_ports ...]".to_owned(),
                                found: "a query for clocks".to_owned(),
                            },
                        ));
                    };
                    sources.extend(nets.iter().map(|&net| (net, *span)));
                    at += 1;
                }
            }
        }
        let period_token = period.ok_or_else(|| unexpected("-period <number>", end))?;
        let period = self.number(period_token.text, Quantity::Time, period_token.span)?;
        let waveform_span = waveform.map(|token| token.span);
        let waveform = match waveform {
            Some(token) => {
                let edges: Vec<&str> = token.text.split_whitespace().collect();
                let [rise, fall] = edges.as_slice() else {
                    return Err(SdcError::new(
                        token.span,
                        SdcErrorKind::InvalidWaveform {
                            text: token.text.to_owned(),
                        },
                    ));
                };
                [
                    self.number(rise, Quantity::Time, within(self.src, token, rise))?,
                    self.number(fall, Quantity::Time, within(self.src, token, fall))?,
                ]
            }
            None => [0.0, period / 2.0],
        };
        let (name, name_span) = match name {
            Some(token) => (token.text.to_owned(), token.span),
            None => match sources.first() {
                Some((net, _)) => (self.netlist.nets[net.0].name.to_owned(), command.span),
                None => {
                    return Err(unexpected(
                        "-name <name>, which a clock without a port needs",
                        end,
                    ));
                }
            },
        };
        let clock = Clock {
            name,
            period,
            waveform,
            sources: sources.iter().map(|&(net, _)| net).collect(),
            propagated: false,
        };
        let span_of = |kind: &SdcErrorKind| match kind {
            SdcErrorKind::InvalidPeriod { .. } => period_token.span,
            SdcErrorKind::InvalidWaveform { .. } => waveform_span.unwrap_or(command.span),
            SdcErrorKind::NotAPort { name } => sources
                .iter()
                .find(|(net, _)| self.netlist.nets[net.0].name == *name)
                .map_or(command.span, |(_, span)| *span),
            _ => name_span,
        };
        sdc.create_clock(clock)
            .map_err(|kind| SdcError::new(span_of(&kind), kind))
    }

    fn set_propagated_clock(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        let mut clocks: Option<&Vec<String>> = None;
        for arg in &args {
            match arg {
                Arg::Flag(flag) => return Err(unknown_flag(command.text, *flag)),
                Arg::Literal(token) => {
                    return Err(unexpected(
                        "a clock query, such as [get_clocks ...]",
                        *token,
                    ));
                }
                Arg::Query { objects, span } => {
                    let Objects::Clocks(found) = objects else {
                        return Err(SdcError::new(
                            *span,
                            SdcErrorKind::Unexpected {
                                expected: "a query for clocks, such as [get_clocks ...]".to_owned(),
                                found: "a query for ports or nets".to_owned(),
                            },
                        ));
                    };
                    if clocks.replace(found).is_some() {
                        return Err(SdcError::new(
                            *span,
                            SdcErrorKind::Unexpected {
                                expected: "the end of the command, which takes one query"
                                    .to_owned(),
                                found: "a second query".to_owned(),
                            },
                        ));
                    }
                }
            }
        }
        let clocks =
            clocks.ok_or_else(|| unexpected("a clock query, such as [get_clocks ...]", end))?;
        for name in clocks {
            sdc.set_propagated_clock(name)
                .map_err(|kind| SdcError::new(command.span, kind))?;
        }
        Ok(())
    }

    /// Reads `set_input_delay`, `set_output_delay`, `set_input_transition`
    /// and `set_load`, which share one shape: a number, and the objects it
    /// applies to.
    fn constrain(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        let mut bounds: Vec<Bound> = Vec::new();
        let mut edges: Vec<Edge> = Vec::new();
        let mut load: Option<LoadKind> = None;
        let mut clock: Option<Token<'a>> = None;
        let mut number: Option<Token<'a>> = None;
        let mut objects: Option<(&Objects, Span)> = None;
        let mut at = 0;
        while at < args.len() {
            match &args[at] {
                Arg::Flag(flag) => {
                    if !flags(command.text).contains(&flag.text) {
                        return Err(unknown_flag(command.text, *flag));
                    }
                    match flag.text {
                        "-min" | "-max" => {
                            let bound = if flag.text == "-min" {
                                Bound::Min
                            } else {
                                Bound::Max
                            };
                            once(&mut bounds, bound, command, *flag)?;
                        }
                        "-rise" | "-fall" => {
                            let edge = if flag.text == "-rise" {
                                Edge::Rise
                            } else {
                                Edge::Fall
                            };
                            once(&mut edges, edge, command, *flag)?;
                        }
                        "-pin_load" | "-wire_load" => {
                            let kind = if flag.text == "-pin_load" {
                                LoadKind::Pin
                            } else {
                                LoadKind::Wire
                            };
                            if load.replace(kind).is_some() {
                                return Err(SdcError::new(
                                    flag.span,
                                    SdcErrorKind::Unexpected {
                                        expected: "one of -pin_load and -wire_load, not both"
                                            .to_owned(),
                                        found: describe(*flag),
                                    },
                                ));
                            }
                        }
                        _ => {
                            if clock.is_some() {
                                return Err(duplicate_flag(command.text, *flag));
                            }
                            clock =
                                Some(self.value(*flag, "a clock name", args.get(at + 1), end)?);
                            at += 1;
                        }
                    }
                }
                Arg::Literal(token) => {
                    let expected = if number.is_none() {
                        number = Some(*token);
                        at += 1;
                        continue;
                    } else if objects.is_none() {
                        "an object query, such as [get_ports ...]"
                    } else {
                        "the end of the command, which takes one number and one query"
                    };
                    return Err(unexpected(expected, *token));
                }
                Arg::Query {
                    objects: found,
                    span,
                } => {
                    if number.is_some() && objects.is_none() {
                        objects = Some((found, *span));
                        at += 1;
                        continue;
                    }
                    let (expected, found) = if number.is_none() {
                        ("a number, before the query", "a query")
                    } else {
                        (
                            "the end of the command, which takes one number and one query",
                            "a second query",
                        )
                    };
                    return Err(SdcError::new(
                        *span,
                        SdcErrorKind::Unexpected {
                            expected: expected.to_owned(),
                            found: found.to_owned(),
                        },
                    ));
                }
            }
            at += 1;
        }
        let number = number.ok_or_else(|| unexpected("a number", end))?;
        let (objects, objects_span) =
            objects.ok_or_else(|| unexpected("an object query, such as [get_ports ...]", end))?;
        let Objects::Nets(nets) = objects else {
            return Err(SdcError::new(
                objects_span,
                SdcErrorKind::Unexpected {
                    expected: "a query for ports or nets, such as [get_ports ...]".to_owned(),
                    found: "a query for clocks".to_owned(),
                },
            ));
        };
        let quantity = if command.text == "set_load" {
            Quantity::Capacitance
        } else {
            Quantity::Time
        };
        let value = self.number(number.text, quantity, number.span)?;
        let bound = match bounds.as_slice() {
            [bound] => Some(*bound),
            _ => None,
        };
        let edge = match edges.as_slice() {
            [edge] => Some(*edge),
            _ => None,
        };
        if let Some(token) = clock {
            sdc.check_clock(Some(token.text))
                .map_err(|kind| SdcError::new(token.span, kind))?;
        }
        let delay = Delay {
            value,
            clock: clock.map(|token| token.text.to_owned()),
        };
        for &net in nets {
            let found = match command.text {
                "set_input_delay" => sdc.set_input_delay(net, bound, delay.clone()),
                "set_output_delay" => sdc.set_output_delay(net, bound, delay.clone()),
                "set_input_transition" => sdc.set_input_transition(net, bound, edge, value),
                _ => sdc.set_load(net, load.unwrap_or(LoadKind::Wire), value),
            };
            found.map_err(|kind| {
                SdcError::new(
                    constrain_span(&kind, command, clock, number, objects_span),
                    kind,
                )
            })?;
        }
        Ok(())
    }
}

/// Where a problem found by `set_input_delay` and the commands shaped like
/// it lies.
fn constrain_span(
    kind: &SdcErrorKind,
    command: Token<'_>,
    clock: Option<Token<'_>>,
    number: Token<'_>,
    objects: Span,
) -> Span {
    match kind {
        SdcErrorKind::UnknownClock { .. } => clock.map_or(command.span, |token| token.span),
        SdcErrorKind::NotANumber { .. } => number.span,
        _ => objects,
    }
}

/// The object names in the text of a braced or quoted word of a query: they
/// are separated by white space, except that a name which starts with a
/// backslash, an escaped identifier, takes the one white space character
/// after it as its own, since that is what ends such an identifier in
/// Verilog and [`BitNet::name`] keeps it.
fn names(text: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = text;
    while !rest.trim_start().is_empty() {
        rest = rest.trim_start();
        let mut end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        if rest.starts_with('\\') {
            if let Some(space) = rest[end..].chars().next() {
                end += space.len_utf8();
                // A linked bit of an escaped bus has its index after that space.
                let suffix = &rest[end..];
                let next = &suffix[..suffix.find(char::is_whitespace).unwrap_or(suffix.len())];
                if next
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .is_some_and(|index| index.parse::<i64>().is_ok())
                {
                    end += next.len();
                }
            }
        }
        names.push(&rest[..end]);
        rest = &rest[end..];
    }
    names
}

/// Whether `bit` is the net bit a query names as `name`: by its Verilog
/// spelling, or by an escaped identifier written without the space that ends
/// it.
fn is_named(bit: &BitNet, name: &str) -> bool {
    bit.name == name || (name.starts_with('\\') && bit.name == format!("{name} "))
}

/// The flags of each command that takes a number and the objects it applies
/// to; `-clock` is the only one that takes a value.
fn flags(command: &str) -> &'static [&'static str] {
    match command {
        "set_input_delay" | "set_output_delay" => &["-min", "-max", "-clock"],
        "set_input_transition" => &["-min", "-max", "-rise", "-fall"],
        _ => &["-pin_load", "-wire_load"],
    }
}

/// Puts `item` on `list`, unless `flag` set it already.
fn once<T: PartialEq>(
    list: &mut Vec<T>,
    item: T,
    command: Token<'_>,
    flag: Token<'_>,
) -> Result<(), SdcError> {
    if list.contains(&item) {
        return Err(duplicate_flag(command.text, flag));
    }
    list.push(item);
    Ok(())
}

/// Whether `text` is a flag, rather than a number or a name: a `-` that no
/// digit or `.` follows.
fn is_flag(text: &str) -> bool {
    text.starts_with('-') && !is_number(text)
}

/// Whether `text` is a decimal number: an optional sign, digits with an
/// optional fraction, and an optional exponent.
fn is_number(text: &str) -> bool {
    fn digits(bytes: &[u8], at: usize) -> (usize, usize) {
        let mut at = at;
        let mut count = 0;
        while bytes.get(at).is_some_and(|byte| byte.is_ascii_digit()) {
            at += 1;
            count += 1;
        }
        (at, count)
    }
    let bytes = text.as_bytes();
    let mut at = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let (after, mut count) = digits(bytes, at);
    at = after;
    if bytes.get(at) == Some(&b'.') {
        let (after, fraction) = digits(bytes, at + 1);
        at = after;
        count += fraction;
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));
        let (after, exponent) = digits(bytes, at + 1 + sign);
        if exponent == 0 {
            return false;
        }
        at = after;
    }
    count > 0 && at == bytes.len()
}

/// The span of `name`, which is one white-space-separated piece of the text
/// of `token`.
fn within(src: &str, token: Token<'_>, name: &str) -> Span {
    let quoted = usize::from(matches!(token.kind, TokenKind::String | TokenKind::Brace));
    let from =
        token.span.start.offset + quoted + (name.as_ptr() as usize - token.text.as_ptr() as usize);
    let mut cursor = Cursor::new(src);
    cursor.rewind_to(token.span.start);
    while cursor.pos().offset < from {
        cursor.bump();
    }
    let start = cursor.pos();
    while cursor.pos().offset < from + name.len() {
        cursor.bump();
    }
    Span::new(start, cursor.pos())
}

/// The most characters of a token shown in an error message before it is cut
/// off.
const SHOWN: usize = 40;

/// How a token is named in an error message.
fn describe(token: Token<'_>) -> String {
    match token.kind {
        TokenKind::Eof => "end of input".to_owned(),
        TokenKind::End => "end of command".to_owned(),
        TokenKind::Word | TokenKind::String | TokenKind::Brace => {
            let mut shown: String = token.text.chars().take(SHOWN).collect();
            if token.text.chars().nth(SHOWN).is_some() {
                shown.push_str("...");
            }
            format!("'{}'", shown.replace('\n', "\\n"))
        }
        TokenKind::LBracket => "'['".to_owned(),
        TokenKind::RBracket => "']'".to_owned(),
        TokenKind::RBrace => "'}'".to_owned(),
    }
}

/// An error saying that `token` sits where `expected` was needed.
fn unexpected(expected: impl Into<String>, token: Token<'_>) -> SdcError {
    SdcError::new(
        token.span,
        SdcErrorKind::Unexpected {
            expected: expected.into(),
            found: describe(token),
        },
    )
}

/// An error saying that what `open` started never ends before `end`.
fn unterminated(what: &'static str, open: Token<'_>, end: Token<'_>) -> SdcError {
    SdcError::new(
        Span::new(open.span.start, end.span.end),
        SdcErrorKind::Unterminated { what },
    )
}

fn unknown_command(command: Token<'_>) -> SdcError {
    SdcError::new(
        command.span,
        SdcErrorKind::UnknownCommand {
            command: command.text.to_owned(),
        },
    )
}

fn unknown_flag(command: &str, flag: Token<'_>) -> SdcError {
    SdcError::new(
        flag.span,
        SdcErrorKind::UnknownFlag {
            command: command.to_owned(),
            flag: flag.text.to_owned(),
        },
    )
}

fn duplicate_flag(command: &str, flag: Token<'_>) -> SdcError {
    SdcError::new(
        flag.span,
        SdcErrorKind::DuplicateFlag {
            command: command.to_owned(),
            flag: flag.text.to_owned(),
        },
    )
}
