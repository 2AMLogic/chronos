//! The reader: the commands of the SDC subset, their flags and their object
//! queries, applied to a [`Constraints`] as they are read.
//!
//! A command is a name and its flags and arguments, up to the line break or
//! `;` that ends it. The commands that constrain ports and nets take flags
//! with or without a value and two arguments in order — the number, then the
//! objects it applies to; the exceptions take their flags in any order, with
//! one number where they have one. A command of the subset takes no other
//! argument: a flag it does not have, a flag given twice and an argument out
//! of place are errors at the token at fault.
//!
//! The objects come from a query in brackets, resolved at once against the
//! netlist the constraints belong to, or against the clocks defined so far.
//! `[get_ports ...]` and `[get_nets ...]` name net bits by their Verilog
//! spelling ([`BitNet::name`](crate::netlist::BitNet::name)), a bit select going
//! in braces, as in `{d[2]}`;
//! `[all_inputs]` and `[all_outputs]` take the port bits by their direction.
//! `[get_cells ...]` names leaf cell instances by path, such as `u_sub/u_leaf`.
//! `[get_pins ...]` names their connections as `instance/pin`. A module pin,
//! such as `u_sub/a`, may be a generated clock source or target, or a
//! `-through` stage. The stage matches loads across the module boundary,
//! including design ports. Names are matched literally. A name that
//! matches nothing is an error at the name. A query for
//! anything else is an unknown command.
//!
//! In a selector of a timing exception, `[list [query] ...]` names what its
//! queries name together. A list holds queries only, and clocks are not mixed
//! with other objects in one.
//!
//! `current_design` with the name of the linked design, and `set_units` with
//! `-time` and `-capacitance` units that are the library's, are read and
//! change nothing.
//!
//! `set_input_delay` and `set_output_delay` take the clock of `-clock` by
//! name or as a query for one clock. The [I/O delay model](super#io-delays)
//! keeps the data edge and reference clock edge independent.
//! `set_clock_uncertainty` takes a clock name in place of its query too.
//!
//! The timing exceptions — `set_false_path`, `set_multicycle_path`,
//! `set_max_delay` and `set_min_delay` — name their paths with `-from`,
//! `-through` and `-to`, each followed by a query, with `-rise_` or `-fall_`
//! in front of each for an edge. A command takes one `-from` and one `-to`,
//! and as many `-through` as it likes, each one stage of the path, in the
//! order written; a command that names none of them is an error.
//!
//! `set_clock_latency` and `set_clock_uncertainty` take flags without
//! values, one number and one query, for clocks or for the ports the
//! clocks are defined on, in either order. `-min` with `-max` (or `-early`
//! with `-late`) and a flag twice are errors at the flag. The uncertainty
//! between two clocks takes `-from` and `-to` in place of the query, each
//! followed by clock names or a `[get_clocks ...]` query; the `-rise_` and
//! `-fall_` forms of the two are errors at the flag.
//!
//! `set_clock_groups` takes one of `-asynchronous`, `-physically_exclusive`
//! and `-logically_exclusive`, an optional `-name` and one or more `-group`,
//! each followed by clock names or a `[get_clocks ...]` query.
//!
//! `set_timing_derate` takes flags without values and one number, the
//! factor, which no unit scales. Exactly one of `-early` and `-late` is
//! needed. The optional object list selects instances, library cells or nets.
//! `[get_lib_cells ...]` takes exact `library/cell` names.
//!
//! `set_disable_timing` takes one query, for cells, pins or ports, and for
//! cells the two pins of an arc with `-from` and `-to`.
//!
//! `set_case_analysis` takes a value, `0`, `zero`, `1` or `one`, and then one
//! query for pins or ports, and no flag. The values `rise`, `rising`, `fall`
//! and `falling`, which keep one edge, are not supported: each is an error at
//! the value.
//!
//! `set_clock_gating_check` takes `-setup` and `-hold`, each with a margin
//! and at least one of the two, `-rise` and `-fall` for the transition of the
//! enable they are for (both without either), `-high` or `-low` for the
//! level of the gated clock, with cells or pins only, and at most one query,
//! for clocks, cells or pins. A later command replaces what it states again.
//!
//! Nothing here panics on input.

use std::collections::HashSet;

use crate::graph::DisabledTiming;
use crate::liberty::{units, Quantity, Span, Units};
use crate::netlist::{HierarchicalPin, NetId, Netlist, Terminal};

use super::lexer::{self, Token, TokenKind};
use super::model::{
    self, ActiveLevel, Bound, Checks, Clock, ClockGatingScope, ClockGroups, ClockLatency,
    ClockRatio, Constraints, Delay, Edge, FalsePath, GeneratedClock, Limit, LoadKind, MinMax,
    MulticyclePath, Path, PathDelayBound, PathObjects, PulseScope, Reference, RiseFall, Selector,
};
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
    Query { objects: PathObjects, span: Span },
}

/// The objects eligible for a timing derate. Library cells can be selected
/// here independently of the instances that appear in a path selector.
enum DerateObjects<'a> {
    Instances(Vec<usize>),
    LibCells(Vec<(&'a str, Span)>),
    Nets(Vec<NetId>),
}

/// A bracketed query before its names are resolved.
struct Query<'a> {
    name: Token<'a>,
    args: Vec<Token<'a>>,
    close: Token<'a>,
    span: Span,
}

/// How the enclosing command uses a pin of a module instance.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PinUse {
    Through,
    ClockSource,
    ClockTarget,
    LeafOnly,
}

impl PinUse {
    fn of(command: &str, previous: Option<&Arg<'_>>) -> Self {
        let flag = match previous {
            Some(Arg::Flag(flag)) => Some(flag.text),
            _ => None,
        };
        match (command, flag) {
            (
                "set_false_path" | "set_multicycle_path" | "set_max_delay" | "set_min_delay",
                Some("-through" | "-rise_through" | "-fall_through"),
            ) => Self::Through,
            ("create_generated_clock", Some("-source")) => Self::ClockSource,
            ("create_generated_clock", _) => Self::ClockTarget,
            _ => Self::LeafOnly,
        }
    }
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
            let limit = match name.text {
                "set_max_transition" => Some(Limit::MaxTransition),
                "set_max_capacitance" => Some(Limit::MaxCapacitance),
                "set_max_fanout" => Some(Limit::MaxFanout),
                _ => None,
            };
            if let Some(limit) = limit {
                self.drive_limit(sdc, name, limit)?;
                continue;
            }
            if name.text == "set_timing_derate" {
                self.set_timing_derate(sdc, name)?;
                continue;
            }
            let (args, end) = self.arguments(name.text, sdc)?;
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
    fn arguments(
        &mut self,
        command: &str,
        sdc: &Constraints<'n>,
    ) -> Result<(Vec<Arg<'a>>, Token<'a>), SdcError> {
        let mut args = Vec::new();
        let end = loop {
            let token = self.bump_argument(false)?;
            match token.kind {
                TokenKind::Word if is_flag(token.text) => args.push(Arg::Flag(token)),
                TokenKind::Word | TokenKind::String | TokenKind::Brace => {
                    args.push(Arg::Literal(token))
                }
                TokenKind::LBracket => {
                    let pin_use = PinUse::of(command, args.last());
                    let (objects, span) = if self.opens_list() && is_selector(command, args.last())
                    {
                        self.list(token, sdc, pin_use)?
                    } else {
                        let query = self.query(token)?;
                        let span = query.span;
                        (self.resolve(query, sdc, pin_use)?, span)
                    };
                    args.push(Arg::Query { objects, span });
                }
                TokenKind::End | TokenKind::Eof => break token,
                TokenKind::RBracket | TokenKind::RBrace => {
                    return Err(unexpected("an argument", token));
                }
            }
        };
        Ok((args, end))
    }

    /// Whether the query after a `[` is `list`.
    fn opens_list(&self) -> bool {
        self.tokens[self.next..]
            .iter()
            .find(|token| token.kind != TokenKind::End)
            .is_some_and(|token| token.kind == TokenKind::Word && token.text == "list")
    }

    /// Reads `[list [query] ...]` from its opening `[`: the union of what the
    /// queries name, each of which is read as it would be alone. A list holds
    /// queries only, and no list.
    fn list(
        &mut self,
        open: Token<'a>,
        sdc: &Constraints<'n>,
        pin_use: PinUse,
    ) -> Result<(PathObjects, Span), SdcError> {
        self.skip_ends();
        self.bump();
        let mut members = Vec::new();
        let close = loop {
            let mut token = self.bump_argument(false)?;
            if token.kind == TokenKind::End {
                self.skip_ends();
                token = self.bump();
                if !matches!(token.kind, TokenKind::RBracket | TokenKind::Eof) {
                    return Err(unexpected("']' closing the list", token));
                }
            }
            match token.kind {
                TokenKind::LBracket => {
                    let query = self.query(token)?;
                    members.push(self.resolve(query, sdc, pin_use)?);
                }
                TokenKind::RBracket => break token,
                TokenKind::Eof => return Err(unterminated("bracketed query", open, token)),
                _ => return Err(unexpected("a query or ']'", token)),
            }
        };
        let span = Span::new(open.span.start, close.span.end);
        if members.is_empty() {
            return Err(unexpected("a query in the list", close));
        }
        let objects = PathObjects::union(members).map_err(|kind| SdcError::new(span, kind))?;
        Ok((objects, span))
    }

    /// Reads a query from its opening `[` through its closing bracket.
    fn query(&mut self, open: Token<'a>) -> Result<Query<'a>, SdcError> {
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
        Ok(Query {
            name,
            args,
            close,
            span: Span::new(open.span.start, close.span.end),
        })
    }

    fn resolve(
        &self,
        query: Query<'a>,
        sdc: &Constraints<'n>,
        pin_use: PinUse,
    ) -> Result<PathObjects, SdcError> {
        let Query {
            name, args, close, ..
        } = query;
        let objects = match name.text {
            "get_ports" => PathObjects::Ports(self.nets(name.text, &args, close)?),
            "get_nets" => PathObjects::Nets(self.nets(name.text, &args, close)?),
            "get_clocks" => PathObjects::Clocks(self.clocks(&args, close, sdc)?),
            "get_cells" => PathObjects::Cells(self.cells(&args, close)?),
            "get_pins" => PathObjects::Pins(self.pins(&args, close, pin_use)?),
            "all_inputs" | "all_outputs" | "all_clocks" => {
                if let Some(token) = args.first() {
                    return Err(unexpected(
                        format!(
                            "']' closing the query of '{}', which names no object",
                            name.text
                        ),
                        *token,
                    ));
                }
                if name.text == "all_clocks" {
                    return Ok(PathObjects::Clocks(
                        sdc.clocks.iter().map(|clock| clock.name.clone()).collect(),
                    ));
                }
                let fits = if name.text == "all_inputs" {
                    model::is_input
                } else {
                    model::is_output
                };
                PathObjects::Ports(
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
        Ok(objects)
    }

    /// Reads the value and the single scope of an SDC electrical rule.
    fn drive_limit(
        &mut self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        kind: Limit,
    ) -> Result<(), SdcError> {
        let number = self.limit_argument(command)?;
        let quantity = match kind {
            Limit::MaxCapacitance => Quantity::Capacitance,
            Limit::MaxTransition => Quantity::Time,
            Limit::MaxFanout => Quantity::Dimensionless,
        };
        let value = self.number(number.text, quantity, number.span)?;
        if value < 0.0 {
            return Err(unexpected("a nonnegative limit", number));
        }
        let open = self.limit_argument(command)?;
        if open.kind != TokenKind::LBracket {
            return Err(unexpected("[current_design] or a port query", open));
        }
        let query = self.query(open)?;
        let end = self.limit_argument(command)?;
        if !matches!(end.kind, TokenKind::End | TokenKind::Eof) {
            return Err(unexpected("the end of the command", end));
        }
        if query.name.text == "current_design" {
            if let Some(extra) = query.args.first() {
                return Err(unexpected("']' closing current_design", *extra));
            }
            sdc.drive_limits.design.insert(kind, value);
            return Ok(());
        }
        let span = query.span;
        let objects = self.resolve(query, sdc, PinUse::LeafOnly)?;
        let PathObjects::Ports(ports) = objects else {
            return Err(SdcError::new(
                span,
                SdcErrorKind::Unexpected {
                    expected: "[current_design] or a port query".to_owned(),
                    found: resolved(&objects).to_owned(),
                },
            ));
        };
        for port in ports {
            let bit = &self.netlist.nets[port.0];
            if kind == Limit::MaxFanout && !bit.port.is_some_and(model::is_input) {
                return Err(SdcError::new(
                    span,
                    SdcErrorKind::NotAnInput {
                        port: bit.name.clone(),
                    },
                ));
            }
            sdc.drive_limits
                .ports
                .entry(port)
                .or_default()
                .insert(kind, value);
        }
        Ok(())
    }

    fn limit_argument(&mut self, command: Token<'a>) -> Result<Token<'a>, SdcError> {
        let token = self.bump_argument(false)?;
        if token.kind == TokenKind::Word && is_flag(token.text) {
            return Err(unknown_flag(command.text, token));
        }
        Ok(token)
    }

    /// The net bits that a `get_ports` or `get_nets` query names in `args`.
    fn nets(
        &self,
        query: &str,
        args: &[Token<'a>],
        close: Token<'a>,
    ) -> Result<Vec<NetId>, SdcError> {
        let ports = query == "get_ports";
        named(
            args,
            close,
            if ports { "a port name" } else { "a net name" },
            bit_names,
            |name, token| {
                let found = self
                    .netlist
                    .nets
                    .iter()
                    .enumerate()
                    .find(|(_, bit)| is_named(&bit.name, name) && (!ports || bit.port.is_some()))
                    .map(|(net, _)| NetId(net))
                    .or_else(|| (!ports).then(|| self.net_at_path(name)).flatten());
                let kind = if ports {
                    SdcErrorKind::UnknownPort {
                        name: name.trim_end().to_owned(),
                    }
                } else {
                    SdcErrorKind::UnknownNet {
                        name: name.trim_end().to_owned(),
                    }
                };
                found.ok_or_else(|| SdcError::new(within(self.src, token, name), kind))
            },
        )
    }

    /// The net bit inside a module instance that `written` names by the
    /// identifiers as they are, `u_sub/a.b` for the escaped net `\a.b ` of
    /// `u_sub`.
    fn net_at_path(&self, written: &str) -> Option<NetId> {
        if !written.contains('/') {
            return None;
        }
        let select = written
            .strip_suffix(']')
            .and_then(|body| body.rsplit_once('['))
            .and_then(|(path, index)| Some((path, index.parse().ok()?)));
        select
            .and_then(|(path, index)| self.netlist.net_by_path(path, Some(index)))
            .or_else(|| self.netlist.net_by_path(written, None))
    }

    /// The clocks that a `get_clocks` query names in `args`, among those
    /// defined so far.
    fn clocks(
        &self,
        args: &[Token<'a>],
        close: Token<'a>,
        sdc: &Constraints<'n>,
    ) -> Result<Vec<String>, SdcError> {
        named(args, close, "a clock name", bit_names, |name, token| {
            // Prefer the linked spelling (an escaped scalar ends in a space).
            sdc.clock(name)
                .or_else(|| sdc.clock(name.trim_end()))
                .map(|clock| clock.name.clone())
                .ok_or_else(|| {
                    SdcError::new(
                        within(self.src, token, name),
                        SdcErrorKind::UnknownClock {
                            name: name.to_owned(),
                        },
                    )
                })
        })
    }

    /// The instances that a `get_cells` query names in `args`, by their index
    /// in [`Netlist::instances`].
    fn cells(&self, args: &[Token<'a>], close: Token<'a>) -> Result<Vec<usize>, SdcError> {
        named(
            args,
            close,
            "a cell name",
            str::split_whitespace,
            |name, token| {
                // Prefer the literal name to Verilog's escaped spelling.
                for path in std::iter::once(name).chain(name.strip_prefix('\\')) {
                    if let Some(cell) = self
                        .netlist
                        .instances
                        .iter()
                        .position(|cell| cell.name == path)
                    {
                        return Ok(cell);
                    }
                    if self.netlist.is_module_instance(path) {
                        return Err(SdcError::new(
                            within(self.src, token, name),
                            SdcErrorKind::Unexpected {
                                expected: "a leaf cell instance".to_owned(),
                                found: format!("module instance {path:?}"),
                            },
                        ));
                    }
                }
                Err(SdcError::new(
                    within(self.src, token, name),
                    SdcErrorKind::UnknownCell {
                        name: name.to_owned(),
                    },
                ))
            },
        )
    }

    /// The connections that a `get_pins` query names in `args`, each written
    /// `instance/pin`: the index of the instance in [`Netlist::instances`] and
    /// of the connection among its `pins`. Module pins resolve to the terminals
    /// that the command uses at that boundary.
    fn pins(
        &self,
        args: &[Token<'a>],
        close: Token<'a>,
        pin_use: PinUse,
    ) -> Result<Vec<Terminal>, SdcError> {
        let mut pins = Vec::new();
        let mut names = HashSet::new();
        visit_names(
            args,
            close,
            "a pin name, such as u1/A",
            str::split_whitespace,
            |name, token| {
                if names.insert(name) {
                    self.add_pin(name, token, pin_use, &mut pins)?;
                }
                Ok(())
            },
        )?;
        // A through stage is the union of the loads. Clock queries still
        // count distinct named pins, even when they share a driver.
        if pin_use == PinUse::Through && names.len() > 1 {
            let mut seen = HashSet::new();
            pins.retain(|pin| seen.insert(*pin));
        }
        Ok(pins)
    }

    /// Adds the terminals selected by one pin name, diagnosing ambiguous
    /// instance boundaries at that name.
    fn add_pin(
        &self,
        name: &str,
        token: Token<'a>,
        pin_use: PinUse,
        pins: &mut Vec<Terminal>,
    ) -> Result<(), SdcError> {
        // Either linked name can contain '/', so distinct boundaries can
        // identify different connections with the same spelling.
        let mut known_cell = false;
        let mut found = None;
        for (slash, _) in name.match_indices('/') {
            known_cell |= self.netlist.is_module_instance(&name[..slash]);
            let Some((instance, cell)) = self
                .netlist
                .instances
                .iter()
                .enumerate()
                .find(|(_, cell)| cell.name == name[..slash])
            else {
                continue;
            };
            known_cell = true;
            if let Some(pin) = cell
                .pins
                .iter()
                .position(|connection| connection.pin.name == name[slash + 1..])
            {
                if found.is_some() {
                    return Err(SdcError::new(
                        within(self.src, token, name),
                        SdcErrorKind::AmbiguousPin {
                            name: name.to_owned(),
                        },
                    ));
                }
                found = Some(Terminal::Pin { instance, pin });
            }
        }
        if let Some(pin) = self.netlist.hierarchical_pin(name) {
            if found.is_some() {
                return Err(SdcError::new(
                    within(self.src, token, name),
                    SdcErrorKind::AmbiguousPin {
                        name: name.to_owned(),
                    },
                ));
            }
            return self.add_boundary_terminals(pin, pin_use, within(self.src, token, name), pins);
        }
        if let Some(terminal) = found {
            pins.push(terminal);
            return Ok(());
        }
        match name.rsplit_once('/') {
            Some((instance, _)) if !known_cell && !instance.is_empty() => Err(SdcError::new(
                piece(self.src, token, name, 0, instance.len()),
                SdcErrorKind::UnknownCell {
                    name: instance.to_owned(),
                },
            )),
            _ => Err(SdcError::new(
                within(self.src, token, name),
                SdcErrorKind::UnknownPin {
                    name: name.to_owned(),
                },
            )),
        }
    }

    /// A through stage reaches the loads on the far side of the boundary,
    /// including output ports. A generated clock source uses the wire driver.
    /// A target can use that driver only if every load crosses the boundary.
    fn add_boundary_terminals(
        &self,
        pin: &HierarchicalPin,
        pin_use: PinUse,
        span: Span,
        pins: &mut Vec<Terminal>,
    ) -> Result<(), SdcError> {
        let inside = |terminal| match terminal {
            Terminal::Pin { instance, .. } => pin.inside.contains(&instance),
            Terminal::Port(_) => false,
        };
        let driver = self.netlist.nets[pin.net.0].driver;
        let driven_inside = driver.is_some_and(inside);
        let mut loads = self
            .netlist
            .wire_loads(pin.net)
            .map(|(_, terminal)| terminal);
        let crosses = |terminal| inside(terminal) != driven_inside;
        let unsupported = |what| SdcError::new(span, SdcErrorKind::Unsupported { what });
        match pin_use {
            PinUse::Through => pins.extend(loads.filter(|&load| crosses(load))),
            PinUse::ClockSource | PinUse::ClockTarget => {
                let driver = driver
                    .filter(|_| pin_use == PinUse::ClockSource || loads.all(crosses))
                    .ok_or_else(|| {
                        unsupported(
                            "a pin of a module instance with no driver, or with loads of \
                                     its wire on the driver's side",
                        )
                    })?;
                pins.push(driver);
            }
            PinUse::LeafOnly => {
                return Err(unsupported(
                    "a pin of a module instance outside -through and generated clocks",
                ))
            }
        }
        Ok(())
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
            "current_design" => self.current_design(args, end),
            "set_units" => self.set_units(name, args, end),
            "create_clock" => self.create_clock(sdc, name, args, end),
            "create_generated_clock" => self.create_generated_clock(sdc, name, args, end),
            "set_propagated_clock" => self.set_propagated_clock(sdc, name, args, end),
            "set_input_delay" | "set_output_delay" | "set_input_transition" | "set_load" => {
                self.constrain(sdc, name, args, end)
            }
            "set_driving_cell" => self.set_driving_cell(sdc, name, args, end),
            "set_false_path" | "set_multicycle_path" | "set_max_delay" | "set_min_delay" => {
                self.exception(sdc, name, args, end)
            }
            "set_clock_latency" | "set_clock_uncertainty" | "set_clock_transition" => {
                self.clock_command(sdc, name, args, end)
            }
            "set_clock_groups" => self.set_clock_groups(sdc, name, args, end),
            "set_disable_timing" => self.disable_timing(sdc, name, args, end),
            "set_case_analysis" => self.set_case_analysis(sdc, name, args, end),
            "set_clock_gating_check" => self.set_clock_gating_check(sdc, name, args, end),
            "set_min_pulse_width" => self.set_min_pulse_width(sdc, name, args, end),
            _ => Err(unknown_command(name)),
        }
    }

    /// Reads `current_design <top>`, which `write_sdc` opens a file with: it
    /// has to name the linked design and changes nothing.
    fn current_design(&self, args: Vec<Arg<'a>>, end: Token<'a>) -> Result<(), SdcError> {
        let top = &self.netlist.module;
        let expected = || format!("the name of the linked design, '{}'", top.trim_end());
        let mut args = args.into_iter();
        match args.next() {
            Some(Arg::Literal(token)) if is_named(top, token.text) => {}
            Some(Arg::Literal(token) | Arg::Flag(token)) => {
                return Err(unexpected(expected(), token))
            }
            Some(Arg::Query { span, .. }) => {
                return Err(SdcError::new(
                    span,
                    SdcErrorKind::Unexpected {
                        expected: expected(),
                        found: "a query".to_owned(),
                    },
                ))
            }
            None => return Err(unexpected(expected(), end)),
        }
        match args.next() {
            None => Ok(()),
            Some(Arg::Literal(token) | Arg::Flag(token)) => {
                Err(unexpected("the end of the command", token))
            }
            Some(Arg::Query { span, .. }) => Err(second_argument("the design", span)),
        }
    }

    /// Reads `set_units`, which declares the units the numbers of the file
    /// are in. The numbers are read in the units of the library whether or
    /// not a file declares them, so a `-time` or `-capacitance` that differs
    /// from the library's is an error, and one that agrees changes nothing.
    fn set_units(
        &self,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        let mut seen: Vec<Quantity> = Vec::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let flag = match arg {
                Arg::Flag(flag) => *flag,
                Arg::Literal(token) => return Err(unexpected("-time or -capacitance", *token)),
                Arg::Query { span, .. } => {
                    return Err(SdcError::new(
                        *span,
                        SdcErrorKind::Unexpected {
                            expected: "-time or -capacitance".to_owned(),
                            found: "a query".to_owned(),
                        },
                    ))
                }
            };
            let (quantity, what) = match flag.text {
                "-time" => (Quantity::Time, "a time unit, such as ns"),
                "-capacitance" => (Quantity::Capacitance, "a capacitance unit, such as pF"),
                _ => return Err(unknown_flag(command.text, flag)),
            };
            once(&mut seen, quantity, command, flag)?;
            let token = self.value(flag, what, args.next(), end)?;
            let declared =
                units::parse(token.text, quantity).ok_or_else(|| unexpected(what, token))?;
            if declared != self.units.scale(quantity) {
                return Err(SdcError::new(
                    token.span,
                    SdcErrorKind::UnitMismatch {
                        flag: flag.text.to_owned(),
                        unit: token.text.to_owned(),
                    },
                ));
            }
        }
        if seen.is_empty() {
            return Err(unexpected("-time or -capacitance", end));
        }
        Ok(())
    }

    /// Reads `set_clock_gating_check`: the margins `-setup` and `-hold`, at
    /// least one of them, the enable transitions they are for, the active
    /// level of the gated clock, and the scope: one query for clocks, cells
    /// or pins, or none for the design.
    fn set_clock_gating_check(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        const OBJECTS: &str = "a query for clocks, cells or pins, such as [get_cells ...]";
        const LEVELS: &str = "-high and -low";
        let mut setup: Option<f64> = None;
        let mut hold: Option<f64> = None;
        let mut edges: Vec<Edge> = Vec::new();
        let mut level: Option<(Token<'a>, ActiveLevel)> = None;
        let mut objects: Option<(&PathObjects, Span)> = None;
        let mut at = 0;
        while let Some(arg) = args.get(at) {
            at += 1;
            match arg {
                Arg::Flag(flag) => match flag.text {
                    "-setup" | "-hold" => {
                        let token = self.value(*flag, "a number", args.get(at), end)?;
                        at += 1;
                        let value = self.number(token.text, Quantity::Time, token.span)?;
                        let slot = if flag.text == "-setup" {
                            &mut setup
                        } else {
                            &mut hold
                        };
                        if slot.replace(value).is_some() {
                            return Err(duplicate_flag(command.text, *flag));
                        }
                    }
                    "-rise" => once(&mut edges, Edge::Rise, command, *flag)?,
                    "-fall" => once(&mut edges, Edge::Fall, command, *flag)?,
                    "-high" => one_of(&mut level, *flag, command.text, LEVELS, ActiveLevel::High)?,
                    "-low" => one_of(&mut level, *flag, command.text, LEVELS, ActiveLevel::Low)?,
                    _ => return Err(unknown_flag(command.text, *flag)),
                },
                Arg::Query {
                    objects: found,
                    span,
                } => {
                    if objects.replace((found, *span)).is_some() {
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
                Arg::Literal(token) => return Err(unexpected(OBJECTS, *token)),
            }
        }
        if setup.is_none() && hold.is_none() {
            return Err(unexpected("-setup or -hold with a margin", end));
        }
        let scopes: Vec<ClockGatingScope> = match objects {
            None => vec![ClockGatingScope::Global],
            Some((PathObjects::Clocks(clocks), _)) => clocks
                .iter()
                .cloned()
                .map(ClockGatingScope::Clock)
                .collect(),
            Some((PathObjects::Cells(cells), _)) => cells
                .iter()
                .copied()
                .map(ClockGatingScope::Instance)
                .collect(),
            Some((PathObjects::Pins(pins), _)) => {
                pins.iter().copied().map(ClockGatingScope::Pin).collect()
            }
            Some((other, span)) => {
                return Err(SdcError::new(
                    span,
                    SdcErrorKind::Unexpected {
                        expected: OBJECTS.to_owned(),
                        found: resolved(other).to_owned(),
                    },
                ))
            }
        };
        if let Some((flag, _)) = level {
            let gates = scopes.iter().all(|scope| {
                matches!(
                    scope,
                    ClockGatingScope::Instance(_) | ClockGatingScope::Pin(_)
                )
            });
            if !gates {
                return Err(unexpected("-high and -low only with cells or pins", flag));
            }
        }
        let rise = edges.is_empty() || edges.contains(&Edge::Rise);
        let fall = edges.is_empty() || edges.contains(&Edge::Fall);
        for scope in scopes {
            let settings = sdc.clock_gating.entry(scope);
            for (value, margins) in [(setup, &mut settings.setup), (hold, &mut settings.hold)] {
                let Some(value) = value else {
                    continue;
                };
                if rise {
                    margins.rise = Some(value);
                }
                if fall {
                    margins.fall = Some(value);
                }
            }
            if let Some((_, level)) = level {
                settings.active = Some(level);
            }
        }
        Ok(())
    }

    /// Reads `set_min_pulse_width [-high | -low] value [objects]`, where the
    /// objects are leaf pins, leaf instances or clocks, and none is the
    /// design.
    fn set_min_pulse_width(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        const OBJECTS: &str = "a query for pins, cells or clocks, such as [get_pins ...]";
        let mut level = None;
        let mut number: Option<Token<'a>> = None;
        let mut objects: Option<(&PathObjects, Span)> = None;
        for arg in &args {
            match arg {
                Arg::Flag(flag) => {
                    let value = match flag.text {
                        "-high" => ActiveLevel::High,
                        "-low" => ActiveLevel::Low,
                        _ => return Err(unknown_flag(command.text, *flag)),
                    };
                    one_of(&mut level, *flag, command.text, "-high and -low", value)?;
                }
                arg => number_or_query(arg, &mut number, &mut objects)?,
            }
        }
        let number = number.ok_or_else(|| unexpected("a number", end))?;
        let value = self.number(number.text, Quantity::Time, number.span)?;
        let level = level.map(|(_, level)| level);
        let (scopes, span) = match objects {
            None => (vec![PulseScope::Global], number.span),
            Some((objects, span)) => {
                let scopes: Vec<PulseScope> = match objects {
                    PathObjects::Pins(pins) => pins.iter().copied().map(PulseScope::Pin).collect(),
                    PathObjects::Cells(cells) => {
                        cells.iter().copied().map(PulseScope::Instance).collect()
                    }
                    PathObjects::Clocks(clocks) => {
                        clocks.iter().cloned().map(PulseScope::Clock).collect()
                    }
                    other => {
                        return Err(SdcError::new(
                            span,
                            SdcErrorKind::Unexpected {
                                expected: OBJECTS.to_owned(),
                                found: resolved(other).to_owned(),
                            },
                        ))
                    }
                };
                (scopes, span)
            }
        };
        // Checked here so that a command naming no object, as `[all_clocks]`
        // does before any clock, still states a valid width.
        if value < 0.0 {
            return Err(SdcError::new(
                number.span,
                SdcErrorKind::InvalidPulseWidth {
                    text: number.text.to_owned(),
                },
            ));
        }
        for scope in scopes {
            sdc.set_min_pulse_width(scope, level, value)
                .map_err(|kind| SdcError::new(span, kind))?;
        }
        Ok(())
    }

    /// Reads `set_case_analysis`: a logic value, then one query for pins or
    /// ports.
    fn set_case_analysis(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        const VALUE: &str = "a logic value: 0, zero, 1 or one";
        const OBJECTS: &str = "a query for pins or ports, such as [get_ports ...]";
        let mut args = args.into_iter();
        let value = match args.next() {
            Some(Arg::Literal(token)) => match token.text {
                "0" | "zero" => false,
                "1" | "one" => true,
                "rise" | "rising" | "fall" | "falling" => {
                    return Err(unexpected(
                        format!("{VALUE}; a case that keeps one edge is not supported"),
                        token,
                    ))
                }
                _ => return Err(unexpected(VALUE, token)),
            },
            Some(Arg::Flag(flag)) => return Err(unknown_flag(command.text, flag)),
            Some(Arg::Query { span, .. }) => {
                return Err(SdcError::new(
                    span,
                    SdcErrorKind::Unexpected {
                        expected: VALUE.to_owned(),
                        found: "a query".to_owned(),
                    },
                ))
            }
            None => return Err(unexpected(VALUE, end)),
        };
        let terminals: Vec<Terminal> = match args.next() {
            Some(Arg::Query { objects, span }) => match objects {
                PathObjects::Pins(pins) => pins,
                PathObjects::Ports(ports) => ports.into_iter().map(Terminal::Port).collect(),
                other => {
                    return Err(SdcError::new(
                        span,
                        SdcErrorKind::Unexpected {
                            expected: OBJECTS.to_owned(),
                            found: resolved(&other).to_owned(),
                        },
                    ))
                }
            },
            Some(Arg::Flag(flag)) => return Err(unknown_flag(command.text, flag)),
            Some(Arg::Literal(token)) => return Err(unexpected(OBJECTS, token)),
            None => return Err(unexpected(OBJECTS, end)),
        };
        match args.next() {
            None => {}
            Some(Arg::Flag(flag)) => return Err(unknown_flag(command.text, flag)),
            Some(Arg::Literal(token)) => return Err(unexpected("the end of the command", token)),
            Some(Arg::Query { span, .. }) => {
                return Err(SdcError::new(
                    span,
                    SdcErrorKind::Unexpected {
                        expected: "the end of the command, which takes one query".to_owned(),
                        found: "a second query".to_owned(),
                    },
                ))
            }
        }
        for terminal in terminals {
            sdc.set_case_analysis(terminal, value)
                .map_err(|kind| SdcError::new(command.span, kind))?;
        }
        Ok(())
    }

    /// Reads `set_disable_timing`: one query for cells, pins or ports, and
    /// with cells `-from` and `-to`, which name the two pins of an arc.
    fn disable_timing(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        const EXPECTED: &str = "a query for cells, pins or ports, such as [get_cells ...]";
        let (mut from, mut to) = (None, None);
        let mut objects: Option<(&PathObjects, Span)> = None;
        let mut at = 0;
        while let Some(arg) = args.get(at) {
            match arg {
                Arg::Flag(flag) => {
                    let slot = match flag.text {
                        "-from" => &mut from,
                        "-to" => &mut to,
                        _ => return Err(unknown_flag(command.text, *flag)),
                    };
                    if slot.is_some() {
                        return Err(duplicate_flag(command.text, *flag));
                    }
                    let pin = self.value(*flag, "a pin name of the cell", args.get(at + 1), end)?;
                    *slot = Some((*flag, pin));
                    at += 1;
                }
                Arg::Literal(token) => return Err(unexpected(EXPECTED, *token)),
                Arg::Query {
                    objects: found,
                    span,
                } => {
                    if objects.replace((found, *span)).is_some() {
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
            at += 1;
        }
        let (objects, span) = objects.ok_or_else(|| unexpected(EXPECTED, end))?;
        let arc = match (from, to) {
            (Some((_, from)), Some((_, to))) => Some((from, to)),
            (None, None) => None,
            (Some((flag, _)), None) => return Err(unexpected("-to with -from", flag)),
            (None, Some((flag, _))) => return Err(unexpected("-from with -to", flag)),
        };
        let selected: Vec<DisabledTiming> = match (objects, arc) {
            (PathObjects::Cells(cells), None) => cells
                .iter()
                .map(|&cell| DisabledTiming::Instance(cell))
                .collect(),
            (PathObjects::Cells(cells), Some((from, to))) => cells
                .iter()
                .map(|&instance| DisabledTiming::Arc {
                    instance,
                    from: from.text.to_owned(),
                    to: to.text.to_owned(),
                })
                .collect(),
            (PathObjects::Pins(pins), None) => pins
                .iter()
                .map(|&pin| DisabledTiming::Terminal(pin))
                .collect(),
            (PathObjects::Ports(ports), None) => ports
                .iter()
                .map(|&port| DisabledTiming::Terminal(Terminal::Port(port)))
                .collect(),
            (objects, arc) => {
                let expected = if arc.is_some() {
                    "a query for cells with -from and -to"
                } else {
                    EXPECTED
                };
                return Err(SdcError::new(
                    span,
                    SdcErrorKind::Unexpected {
                        expected: expected.to_owned(),
                        found: resolved(objects).to_owned(),
                    },
                ));
            }
        };
        for disable in selected {
            sdc.set_disable_timing(disable).map_err(|kind| {
                // A pin that the cell does not have is at its name.
                let at = match (&kind, arc) {
                    (SdcErrorKind::UnknownPin { name }, Some((from, to))) => {
                        let is_from = name.ends_with(&format!("/{}", from.text));
                        if is_from {
                            from.span
                        } else {
                            to.span
                        }
                    }
                    (SdcErrorKind::NoTimingArc { .. }, _) => command.span,
                    _ => span,
                };
                SdcError::new(at, kind)
            })?;
        }
        Ok(())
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
        let mut add: Option<Token<'a>> = None;
        let mut sources: Vec<(NetId, Span)> = Vec::new();
        let mut at = 0;
        while let Some(arg) = args.get(at) {
            match arg {
                Arg::Flag(flag) => {
                    if flag.text == "-add" {
                        if add.replace(*flag).is_some() {
                            return Err(duplicate_flag(command.text, *flag));
                        }
                        at += 1;
                        continue;
                    }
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
                    let (PathObjects::Nets(nets) | PathObjects::Ports(nets)) = objects else {
                        return Err(SdcError::new(
                            *span,
                            SdcErrorKind::Unexpected {
                                expected: "a query for ports, such as [get_ports ...]".to_owned(),
                                found: resolved(objects).to_owned(),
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
        // `-add` keeps the clocks defined on the same ports, which a clock
        // named after a port could not be told apart from.
        let add = match add {
            Some(flag) if name.is_none() => {
                return Err(unexpected("-name with -add", flag));
            }
            Some(flag) => Some(flag),
            None => None,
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
            latency: ClockLatency::default(),
            transition: Default::default(),
            uncertainty: MinMax::default(),
            generated: None,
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
        let defined = if add.is_some() {
            sdc.add_clock(clock)
        } else {
            sdc.create_clock(clock)
        };
        defined.map_err(|kind| SdcError::new(span_of(&kind), kind))
    }

    fn create_generated_clock(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        const METHOD: &str = "exactly one of -divide_by, -multiply_by and -edges";
        let mut name: Option<Token<'a>> = None;
        let mut master: Option<(String, Span)> = None;
        let mut method: Option<(&str, ClockRatio)> = None;
        let mut shift = None;
        let mut duty = None;
        let mut invert: Option<Token<'a>> = None;
        let mut combinational: Option<Token<'a>> = None;
        let mut add: Option<Token<'a>> = None;
        let mut source: Option<(Terminal, Span)> = None;
        let mut target: Option<(Terminal, Span)> = None;
        let mut at = 0;
        while let Some(arg) = args.get(at) {
            at += 1;
            let flag = match arg {
                Arg::Flag(flag) => *flag,
                Arg::Literal(token) => {
                    return Err(unexpected(
                        "a flag, or a query such as [get_pins ...]",
                        *token,
                    ));
                }
                Arg::Query { objects, span } => {
                    if target.is_some() {
                        return Err(second_argument("the port or pin of the clock", *span));
                    }
                    target = Some((one_terminal(objects, *span)?, *span));
                    continue;
                }
            };
            let next = args.get(at);
            match flag.text {
                "-invert" => {
                    if invert.replace(flag).is_some() {
                        return Err(duplicate_flag(command.text, flag));
                    }
                    continue;
                }
                "-combinational" => {
                    if combinational.replace(flag).is_some() {
                        return Err(duplicate_flag(command.text, flag));
                    }
                    continue;
                }
                "-add" => {
                    if add.replace(flag).is_some() {
                        return Err(duplicate_flag(command.text, flag));
                    }
                    continue;
                }
                "-source" => {
                    if source.is_some() {
                        return Err(duplicate_flag(command.text, flag));
                    }
                    let Some(Arg::Query { objects, span }) = next else {
                        return Err(SdcError::new(
                            flag.span,
                            SdcErrorKind::Unexpected {
                                expected: "a port or pin query after -source".to_owned(),
                                found: "no query".to_owned(),
                            },
                        ));
                    };
                    source = Some((one_terminal(objects, *span)?, *span));
                }
                "-master_clock" => {
                    if master.is_some() {
                        return Err(duplicate_flag(command.text, flag));
                    }
                    master = Some(match next {
                        Some(Arg::Query {
                            objects: PathObjects::Clocks(clocks),
                            span,
                        }) if clocks.len() == 1 => (clocks[0].clone(), *span),
                        _ => {
                            let token = self.value(flag, "a clock name", next, end)?;
                            sdc.check_clock(Some(token.text))
                                .map_err(|kind| SdcError::new(token.span, kind))?;
                            (token.text.to_owned(), token.span)
                        }
                    });
                }
                "-name" => {
                    if name.is_some() {
                        return Err(duplicate_flag(command.text, flag));
                    }
                    name = Some(self.value(flag, "a clock name", next, end)?);
                }
                "-divide_by" | "-multiply_by" | "-edges" => {
                    if let Some((previous, _)) = method {
                        if previous == flag.text {
                            return Err(duplicate_flag(command.text, flag));
                        }
                        return Err(unexpected(METHOD, flag));
                    }
                    let value =
                        self.value(flag, &format!("an argument to {}", flag.text), next, end)?;
                    method = Some((flag.text, self.clock_ratio(flag.text, value)?));
                    // `-combinational` keeps the master's waveform, as a
                    // division by one does; any other ratio is refused.
                    if let Some(at) = combinational {
                        if method.is_some_and(|(_, ratio)| ratio != ClockRatio::Divide(1)) {
                            return Err(unexpected("-divide_by 1 with -combinational", at));
                        }
                    }
                }
                "-edge_shift" | "-duty_cycle" => {
                    let slot = if flag.text == "-edge_shift" {
                        &mut shift
                    } else {
                        &mut duty
                    };
                    if slot.is_some() {
                        return Err(duplicate_flag(command.text, flag));
                    }
                    let value =
                        self.value(flag, &format!("an argument to {}", flag.text), next, end)?;
                    *slot = Some((flag, value));
                }
                _ => return Err(unknown_flag(command.text, flag)),
            }
            at += 1;
        }
        if let Some(flag) = add {
            if name.is_none() {
                return Err(unexpected("-name with -add", flag));
            }
            if master.is_none() {
                return Err(unexpected("-master_clock with -add", flag));
            }
        }
        let mut ratio = method.map(|(_, ratio)| ratio);
        if combinational.is_some() && ratio.is_none() {
            ratio = Some(ClockRatio::Divide(1));
        }
        if let Some((flag, token)) = shift {
            let Some(ClockRatio::Edges { shifts, .. }) = &mut ratio else {
                return Err(unexpected("-edges with -edge_shift", flag));
            };
            *shifts =
                self.clock_triplet(token, "three finite time offsets for -edge_shift", |word| {
                    self.number(word, Quantity::Time, token.span).ok()
                })?;
        }
        if let Some((flag, token)) = duty {
            let Some(ClockRatio::Multiply(n)) = ratio else {
                return Err(unexpected("-multiply_by with -duty_cycle", flag));
            };
            let percent = factor(token.text, token.span)
                .ok()
                .filter(|p| (0.0..=100.0).contains(p))
                .ok_or_else(|| unexpected("a percentage from 0 to 100 for -duty_cycle", token))?;
            ratio = Some(ClockRatio::MultiplyWithDutyCycle { factor: n, percent });
        }
        let ratio = ratio.ok_or_else(|| unexpected(METHOD, end))?;
        if let (Some(flag), ClockRatio::Edges { .. }) = (invert, ratio) {
            return Err(unexpected("-edges without -invert", flag));
        }
        let (source, _) = source.ok_or_else(|| unexpected("-source <port or pin>", end))?;
        let (target, _) = target.ok_or_else(|| unexpected("the port or pin of the clock", end))?;
        let (name, name_span) = match name {
            Some(token) => (token.text.to_owned(), token.span),
            None => (self.netlist.report_name(target), command.span),
        };
        let clock = Clock {
            generated: Some(GeneratedClock {
                target,
                source,
                master: master.map(|(name, _)| name),
                ratio,
                invert: invert.is_some(),
                combinational: combinational.is_some(),
            }),
            ..Clock::new(name, 0.0)
        };
        let defined = if add.is_some() {
            sdc.add_clock(clock)
        } else {
            sdc.create_clock(clock)
        };
        defined.map_err(|kind| SdcError::new(name_span, kind))
    }

    /// The primary waveform selection, before applying its optional modifiers.
    fn clock_ratio(&self, flag: &str, value: Token<'a>) -> Result<ClockRatio, SdcError> {
        if flag == "-edges" {
            let mut previous = 0;
            let indices = self.clock_triplet(
                value,
                "three strictly increasing positive integers for -edges",
                |word| {
                    let index: u32 = word.parse().ok()?;
                    if index <= previous {
                        return None;
                    }
                    previous = index;
                    Some(index)
                },
            )?;
            return Ok(ClockRatio::Edges {
                indices,
                shifts: [0.0; 3],
            });
        }
        let n = value
            .text
            .parse::<u32>()
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(|| {
                SdcError::new(
                    value.span,
                    SdcErrorKind::InvalidFactor {
                        text: value.text.to_owned(),
                    },
                )
            })?;
        Ok(if flag == "-divide_by" {
            ClockRatio::Divide(n)
        } else {
            ClockRatio::Multiply(n)
        })
    }

    /// Three values in one Tcl word. Report a bad member at its own span.
    fn clock_triplet<T>(
        &self,
        token: Token<'a>,
        expected: &str,
        mut parse: impl FnMut(&str) -> Option<T>,
    ) -> Result<[T; 3], SdcError> {
        let mut words = token.text.split_whitespace();
        let [Some(a), Some(b), Some(c), None] = std::array::from_fn(|_| words.next()) else {
            return Err(unexpected(expected, token));
        };
        let mut member = |word: &str| {
            parse(word).ok_or_else(|| {
                SdcError::new(
                    within(self.src, token, word),
                    SdcErrorKind::Unexpected {
                        expected: expected.to_owned(),
                        found: word.to_owned(),
                    },
                )
            })
        };
        Ok([member(a)?, member(b)?, member(c)?])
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
                    let PathObjects::Clocks(found) = objects else {
                        return Err(SdcError::new(
                            *span,
                            SdcErrorKind::Unexpected {
                                expected: "a query for clocks, such as [get_clocks ...]".to_owned(),
                                found: resolved(objects).to_owned(),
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
        let mut clock: Option<(&str, Span)> = None;
        let mut add_delay = false;
        let mut clock_fall = false;
        let mut number: Option<Token<'a>> = None;
        let mut objects: Option<(&PathObjects, Span)> = None;
        let mut at = 0;
        while at < args.len() {
            match &args[at] {
                Arg::Flag(flag) => match (command.text, flag.text) {
                    (
                        "set_input_delay" | "set_output_delay" | "set_input_transition",
                        "-min" | "-max",
                    ) => {
                        let bound = if flag.text == "-min" {
                            Bound::Min
                        } else {
                            Bound::Max
                        };
                        once(&mut bounds, bound, command, *flag)?;
                    }
                    (
                        "set_input_delay" | "set_output_delay" | "set_input_transition",
                        "-rise" | "-fall",
                    ) => {
                        let edge = if flag.text == "-rise" {
                            Edge::Rise
                        } else {
                            Edge::Fall
                        };
                        once(&mut edges, edge, command, *flag)?;
                    }
                    ("set_load", "-pin_load" | "-wire_load") => {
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
                    ("set_input_delay" | "set_output_delay", "-clock") => {
                        if clock.is_some() {
                            return Err(duplicate_flag(command.text, *flag));
                        }
                        clock = Some(self.delay_clock(*flag, args.get(at + 1), end)?);
                        at += 1;
                    }
                    ("set_input_delay" | "set_output_delay", "-clock_fall") => {
                        if std::mem::replace(&mut clock_fall, true) {
                            return Err(duplicate_flag(command.text, *flag));
                        }
                    }
                    ("set_input_delay" | "set_output_delay", "-add_delay") => {
                        if std::mem::replace(&mut add_delay, true) {
                            return Err(duplicate_flag(command.text, *flag));
                        }
                    }
                    _ => return Err(unknown_flag(command.text, *flag)),
                },
                Arg::Query { span, .. } if number.is_none() => {
                    return Err(SdcError::new(
                        *span,
                        SdcErrorKind::Unexpected {
                            expected: "a number, before the query".to_owned(),
                            found: "a query".to_owned(),
                        },
                    ));
                }
                arg => number_or_query(arg, &mut number, &mut objects)?,
            }
            at += 1;
        }
        let number = number.ok_or_else(|| unexpected("a number", end))?;
        let (objects, objects_span) =
            objects.ok_or_else(|| unexpected("an object query, such as [get_ports ...]", end))?;
        let (PathObjects::Nets(nets) | PathObjects::Ports(nets)) = objects else {
            return Err(SdcError::new(
                objects_span,
                SdcErrorKind::Unexpected {
                    expected: "a query for ports or nets, such as [get_ports ...]".to_owned(),
                    found: resolved(objects).to_owned(),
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
        if let Some((name, span)) = clock {
            sdc.check_clock(Some(name))
                .map_err(|kind| SdcError::new(span, kind))?;
        }
        let delay = Delay {
            value,
            clock: clock.map(|(name, _)| name.to_owned()),
        };
        let options = super::DelayOptions {
            bound,
            data_edge: edge,
            clock_edge: if clock_fall { Edge::Fall } else { Edge::Rise },
            add: add_delay,
        };
        for &net in nets {
            let found = match command.text {
                "set_input_delay" => sdc.set_input_delay(net, options, delay.clone()),
                "set_output_delay" => sdc.set_output_delay(net, options, delay.clone()),
                "set_input_transition" => sdc.set_input_transition(net, bound, edge, value),
                _ => sdc.set_load(net, load.unwrap_or(LoadKind::Wire), value),
            };
            found.map_err(|kind| {
                let span = constrain_span(&kind, command, clock, number, objects_span);
                SdcError::new(span, kind)
            })?;
        }
        Ok(())
    }

    /// The clock after `-clock`: a clock name as written, or a query that
    /// resolves to one clock, with where it is written.
    fn delay_clock<'p>(
        &self,
        flag: Token<'a>,
        next: Option<&'p Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(&'p str, Span), SdcError>
    where
        'a: 'p,
    {
        match next {
            Some(Arg::Query {
                objects: PathObjects::Clocks(clocks),
                span,
            }) => match clocks.as_slice() {
                [clock] => Ok((clock, *span)),
                _ => Err(SdcError::new(
                    *span,
                    SdcErrorKind::Unexpected {
                        expected: "a query for one clock".to_owned(),
                        found: format!("a query for {} clocks", clocks.len()),
                    },
                )),
            },
            Some(Arg::Query { objects, span }) => Err(SdcError::new(
                *span,
                SdcErrorKind::Unexpected {
                    expected: "a clock name or [get_clocks ...]".to_owned(),
                    found: resolved(objects).to_owned(),
                },
            )),
            _ => {
                let token = self.value(flag, "a clock name", next, end)?;
                Ok((token.text, token.span))
            }
        }
    }

    /// Reads `set_driving_cell`: the cell with `-lib_cell`, its output pin
    /// with `-pin` and its input pin with `-from_pin`, the transition at that
    /// pin with `-input_transition_rise` and `-input_transition_fall`, the
    /// edges with `-rise` and `-fall` and the analyses with `-min` and
    /// `-max`, each flag at most once, and then one query for the input
    /// ports the cell drives. Any other flag is refused at itself, as the
    /// `-library`, `-multiply_by`, `-dont_scale` and `-no_design_rule` of the
    /// command are.
    fn set_driving_cell(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        let mut lib_cell: Option<Token<'a>> = None;
        let mut pin: Option<Token<'a>> = None;
        let mut from_pin: Option<Token<'a>> = None;
        let mut input_rise: Option<Token<'a>> = None;
        let mut input_fall: Option<Token<'a>> = None;
        let mut bounds: Vec<Bound> = Vec::new();
        let mut edges: Vec<Edge> = Vec::new();
        let mut objects: Option<(&PathObjects, Span)> = None;
        let mut at = 0;
        while let Some(arg) = args.get(at) {
            match arg {
                Arg::Flag(flag) => {
                    let (slot, what) = match flag.text {
                        "-lib_cell" => (&mut lib_cell, "a liberty cell name"),
                        "-pin" => (&mut pin, "an output pin of the cell"),
                        "-from_pin" => (&mut from_pin, "an input pin of the cell"),
                        "-input_transition_rise" => (&mut input_rise, "a transition"),
                        "-input_transition_fall" => (&mut input_fall, "a transition"),
                        "-min" => {
                            once(&mut bounds, Bound::Min, command, *flag)?;
                            at += 1;
                            continue;
                        }
                        "-max" => {
                            once(&mut bounds, Bound::Max, command, *flag)?;
                            at += 1;
                            continue;
                        }
                        "-rise" => {
                            once(&mut edges, Edge::Rise, command, *flag)?;
                            at += 1;
                            continue;
                        }
                        "-fall" => {
                            once(&mut edges, Edge::Fall, command, *flag)?;
                            at += 1;
                            continue;
                        }
                        _ => return Err(unknown_flag(command.text, *flag)),
                    };
                    if slot.is_some() {
                        return Err(duplicate_flag(command.text, *flag));
                    }
                    *slot = Some(self.value(*flag, what, args.get(at + 1), end)?);
                    at += 1;
                }
                Arg::Literal(token) => {
                    return Err(unexpected(
                        "a flag, or a port query such as [get_ports ...]",
                        *token,
                    ))
                }
                Arg::Query {
                    objects: found,
                    span,
                } => {
                    if objects.replace((found, *span)).is_some() {
                        return Err(second_argument("the ports the cell drives", *span));
                    }
                }
            }
            at += 1;
        }
        let lib_cell = lib_cell.ok_or_else(|| unexpected("-lib_cell <cell>", end))?;
        let expected = "a query for input ports, such as [get_ports ...]";
        let (objects, objects_span) = objects.ok_or_else(|| unexpected(expected, end))?;
        let ports = match objects {
            PathObjects::Ports(ports) => ports,
            // A pin inside the block is named, as an error names a port.
            PathObjects::Pins(pins) => {
                let name = pins
                    .first()
                    .map(|pin| self.netlist.report_name(*pin))
                    .unwrap_or_default();
                return Err(SdcError::new(objects_span, SdcErrorKind::NotAPort { name }));
            }
            other => {
                return Err(SdcError::new(
                    objects_span,
                    SdcErrorKind::Unexpected {
                        expected: expected.to_owned(),
                        found: resolved(other).to_owned(),
                    },
                ))
            }
        };
        let transition = |token: Option<Token<'a>>| -> Result<f64, SdcError> {
            token.map_or(Ok(0.0), |token| {
                self.number(token.text, Quantity::Time, token.span)
            })
        };
        let input_transition = RiseFall {
            rise: transition(input_rise)?,
            fall: transition(input_fall)?,
        };
        let bound = match bounds.as_slice() {
            [bound] => Some(*bound),
            _ => None,
        };
        let edge = match edges.as_slice() {
            [edge] => Some(*edge),
            _ => None,
        };
        for &port in ports {
            sdc.set_driving_cell(
                port,
                bound,
                edge,
                lib_cell.text,
                pin.map(|token| token.text),
                from_pin.map(|token| token.text),
                input_transition,
            )
            .map_err(|kind| {
                let span = match &kind {
                    SdcErrorKind::UnknownLibCell { .. } => lib_cell.span,
                    SdcErrorKind::UnknownLibPin { pin: named, .. } => match (pin, from_pin) {
                        (Some(token), _) if token.text == *named => token.span,
                        (_, Some(token)) => token.span,
                        _ => command.span,
                    },
                    SdcErrorKind::NotANumber { text } => [input_rise, input_fall]
                        .into_iter()
                        .flatten()
                        .find(|token| token.text == text.as_str())
                        .map_or(command.span, |token| token.span),
                    SdcErrorKind::NotAnInput { .. } | SdcErrorKind::NotAPort { .. } => objects_span,
                    _ => command.span,
                };
                SdcError::new(span, kind)
            })?;
        }
        Ok(())
    }

    /// Reads a clock command with flags, one number and a clock query.
    /// Latency and uncertainty commands can also query clock source ports.
    fn clock_command(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        let latency = command.text == "set_clock_latency";
        let transition = command.text == "set_clock_transition";
        let uncertainty = !latency && !transition;
        const CONDITIONS: &str = "-min and -max";
        const VARIATIONS: &str = "-early and -late";
        let mut condition = None;
        let mut variation = None;
        let mut edges: Vec<Edge> = Vec::new();
        let mut checks: Vec<Checks> = Vec::new();
        let mut source: Option<Token<'a>> = None;
        let mut number: Option<Token<'a>> = None;
        let mut objects: Option<(&PathObjects, Span)> = None;
        let (mut from, mut to) = (None, None);
        // A clock named by a word in place of the query, as `write_sdc`
        // writes `set_clock_uncertainty`.
        let mut bare: Option<Token<'a>> = None;
        let mut at = 0;
        while let Some(arg) = args.get(at) {
            at += 1;
            match arg {
                Arg::Literal(token)
                    if uncertainty && number.is_some() && objects.is_none() && bare.is_none() =>
                {
                    bare = Some(*token);
                }
                Arg::Query { span, .. } if bare.is_some() => {
                    return Err(second_argument("the clock of the uncertainty", *span));
                }
                Arg::Literal(token) if bare.is_some() => {
                    return Err(unexpected(
                        "the end of the command, which takes one number and one clock",
                        *token,
                    ));
                }
                Arg::Flag(flag) => {
                    if uncertainty {
                        match flag.text {
                            "-from" | "-rise_from" | "-fall_from" | "-to" | "-rise_to"
                            | "-fall_to" => {
                                let (slot, family) = if flag.text.ends_with("from") {
                                    (&mut from, "-from, -rise_from and -fall_from")
                                } else {
                                    (&mut to, "-to, -rise_to and -fall_to")
                                };
                                let clocks =
                                    self.clock_list(sdc, command, *flag, args.get(at), end)?;
                                let selected = (edge_of(flag.text), clocks);
                                one_of(slot, *flag, command.text, family, selected)?;
                                at += 1;
                                continue;
                            }
                            _ => {}
                        }
                    }
                    match flag.text {
                        "-source" if latency => {
                            if source.replace(*flag).is_some() {
                                return Err(duplicate_flag(command.text, *flag));
                            }
                        }
                        "-min" if !uncertainty => {
                            one_of(&mut condition, *flag, command.text, CONDITIONS, Bound::Min)?
                        }
                        "-max" if !uncertainty => {
                            one_of(&mut condition, *flag, command.text, CONDITIONS, Bound::Max)?
                        }
                        "-early" if latency => {
                            one_of(&mut variation, *flag, command.text, VARIATIONS, Bound::Min)?
                        }
                        "-late" if latency => {
                            one_of(&mut variation, *flag, command.text, VARIATIONS, Bound::Max)?
                        }
                        "-rise" if !uncertainty => once(&mut edges, Edge::Rise, command, *flag)?,
                        "-fall" if !uncertainty => once(&mut edges, Edge::Fall, command, *flag)?,
                        "-setup" if uncertainty => {
                            once(&mut checks, Checks::Setup, command, *flag)?
                        }
                        "-hold" if uncertainty => once(&mut checks, Checks::Hold, command, *flag)?,
                        _ => return Err(unknown_flag(command.text, *flag)),
                    }
                }
                arg => number_or_query(arg, &mut number, &mut objects)?,
            }
        }
        let number = number.ok_or_else(|| unexpected("a number", end))?;
        let expected_query = if transition {
            "a query for clocks, such as [get_clocks ...]"
        } else {
            "a query for clocks or ports, such as [get_clocks ...]"
        };
        let pair = match (from, to) {
            (Some((_, from)), Some((_, to))) => Some((from, to)),
            (None, None) => None,
            (Some((flag, _)), None) => return Err(unexpected("-to with -from", flag)),
            (None, Some((flag, _))) => return Err(unexpected("-from with -to", flag)),
        };
        if let Some((from, to)) = pair {
            if let Some(token) = bare {
                return Err(unexpected("no clock beside -from and -to", token));
            }
            if let Some((_, span)) = objects {
                return Err(SdcError::new(
                    span,
                    SdcErrorKind::Unexpected {
                        expected: "no object list beside -from and -to".to_owned(),
                        found: "a query".to_owned(),
                    },
                ));
            }
            let value = self.number(number.text, Quantity::Time, number.span)?;
            let bound = match checks.as_slice() {
                [Checks::Setup] => Some(Bound::Max),
                [Checks::Hold] => Some(Bound::Min),
                _ => None,
            };
            let ((launch, from), (capture, to)) = (from, to);
            for from in &from {
                for to in &to {
                    sdc.set_interclock_uncertainty((from, launch), (to, capture), bound, value)
                        .map_err(|kind| SdcError::new(number.span, kind))?;
                }
            }
            return Ok(());
        }
        let named;
        let (objects, objects_span) = match bare {
            Some(token) => {
                named = PathObjects::Clocks(self.clocks(&[token], token, sdc)?);
                (&named, token.span)
            }
            None => objects.ok_or_else(|| unexpected(expected_query, end))?,
        };
        let value = self.number(number.text, Quantity::Time, number.span)?;
        // A setup uncertainty is the late one and a hold uncertainty the
        // early one; a latency names its analyses itself.
        let bound = match (latency, checks.as_slice()) {
            _ if transition => condition.map(|(_, bound)| bound),
            (true, _) => latency_bound(source.is_some(), condition, variation)?,
            (false, [Checks::Setup]) => Some(Bound::Max),
            (false, [Checks::Hold]) => Some(Bound::Min),
            (false, _) => None,
        };
        let edge = match edges.as_slice() {
            [edge] => Some(*edge),
            _ => None,
        };
        let found = match objects {
            PathObjects::Clocks(clocks) => clocks.iter().try_for_each(|clock| {
                if latency {
                    sdc.set_clock_latency(clock, source.is_some(), bound, edge, value)
                } else if transition {
                    sdc.set_clock_transition(clock, bound, edge, value)
                } else {
                    sdc.set_clock_uncertainty(clock, bound, value)
                }
            }),
            PathObjects::Ports(ports) if !transition => ports.iter().try_for_each(|&port| {
                if latency {
                    // The port stands for the clocks defined on it.
                    let clocks: Vec<String> = sdc
                        .clocks_from(port)
                        .map(|clock| clock.name.clone())
                        .collect();
                    if clocks.is_empty() {
                        return Err(SdcErrorKind::NotAClockSource {
                            port: sdc.netlist().nets[port.0].name.to_owned(),
                        });
                    }
                    clocks.iter().try_for_each(|clock| {
                        sdc.set_clock_latency(clock, source.is_some(), bound, edge, value)
                    })
                } else {
                    sdc.set_port_clock_uncertainty(port, bound, value)
                }
            }),
            objects => Err(SdcErrorKind::Unexpected {
                expected: expected_query.to_owned(),
                found: resolved(objects).to_owned(),
            }),
        };
        found.map_err(|kind| {
            let span = match kind {
                SdcErrorKind::NotANumber { .. } => number.span,
                _ => objects_span,
            };
            SdcError::new(span, kind)
        })
    }

    /// The clocks `flag` names: the value after it, either names as words or
    /// a `[get_clocks ...]` query.
    fn clock_list(
        &self,
        sdc: &Constraints<'n>,
        command: Token<'a>,
        flag: Token<'a>,
        next: Option<&Arg<'a>>,
        end: Token<'a>,
    ) -> Result<Vec<String>, SdcError> {
        const EXPECTED: &str = "a clock name or [get_clocks ...]";
        match next {
            Some(Arg::Literal(token)) => self.clocks(std::slice::from_ref(token), *token, sdc),
            Some(Arg::Query {
                objects: PathObjects::Clocks(clocks),
                ..
            }) => Ok(clocks.clone()),
            Some(Arg::Query { objects, span }) => Err(SdcError::new(
                *span,
                SdcErrorKind::Unexpected {
                    expected: format!("{EXPECTED} after {} {}", command.text, flag.text),
                    found: resolved(objects).to_owned(),
                },
            )),
            Some(Arg::Flag(token)) => Err(unexpected(EXPECTED, *token)),
            None => Err(unexpected(EXPECTED, end)),
        }
    }

    /// Reads `set_clock_groups`: one relation flag, an optional `-name` and
    /// the clocks of each `-group`.
    fn set_clock_groups(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        const RELATIONS: &str = "-asynchronous, -physically_exclusive and -logically_exclusive";
        let mut relation = None;
        let mut name: Option<Token<'a>> = None;
        let mut groups = ClockGroups::default();
        // Where each group is written, for a clock that is in two.
        let mut spans = Vec::new();
        let mut at = 0;
        while let Some(arg) = args.get(at) {
            let flag = match arg {
                Arg::Flag(flag) => *flag,
                Arg::Literal(token) => return Err(unexpected("-group before clocks", *token)),
                Arg::Query { span, .. } => {
                    return Err(SdcError::new(
                        *span,
                        SdcErrorKind::Unexpected {
                            expected: "-group before a query".to_owned(),
                            found: "a query".to_owned(),
                        },
                    ));
                }
            };
            at += 1;
            match flag.text {
                "-asynchronous" | "-physically_exclusive" | "-logically_exclusive" => {
                    one_of(&mut relation, flag, command.text, RELATIONS, ())?
                }
                "-name" => {
                    if name.is_some() {
                        return Err(duplicate_flag(command.text, flag));
                    }
                    name = Some(self.value(flag, "a name", args.get(at), end)?);
                    at += 1;
                }
                "-group" => {
                    let value = args.get(at);
                    groups
                        .groups
                        .push(self.clock_list(sdc, command, flag, value, end)?);
                    spans.push(match value {
                        Some(Arg::Literal(token)) => token.span,
                        Some(Arg::Query { span, .. }) => *span,
                        _ => flag.span,
                    });
                    at += 1;
                }
                _ => return Err(unknown_flag(command.text, flag)),
            }
        }
        if relation.is_none() {
            return Err(unexpected(
                "-asynchronous, -physically_exclusive or -logically_exclusive",
                end,
            ));
        }
        if groups.groups.is_empty() {
            return Err(unexpected("-group <clocks>", end));
        }
        groups.name = name.map(|token| token.text.to_owned());
        let written = groups.groups.clone();
        sdc.set_clock_groups(groups).map_err(|kind| {
            // At the second group that names the clock.
            let span = match &kind {
                SdcErrorKind::ClockInTwoGroups { name } => written
                    .iter()
                    .zip(&spans)
                    .filter(|(group, _)| group.contains(name))
                    .nth(1)
                    .map_or(command.span, |(_, span)| *span),
                _ => command.span,
            };
            SdcError::new(span, kind)
        })
    }

    fn derate_query(
        &mut self,
        open: Token<'a>,
        command: Token<'a>,
        sdc: &Constraints<'n>,
    ) -> Result<(DerateObjects<'a>, Span), SdcError> {
        let query = self.query(open)?;
        let span = query.span;
        let objects = if query.name.text == "get_lib_cells" {
            let mut cells = Vec::new();
            visit_names(
                &query.args,
                query.close,
                "a library/cell name",
                str::split_whitespace,
                |name, token| {
                    cells.push((name, within(self.src, token, name)));
                    Ok(())
                },
            )?;
            DerateObjects::LibCells(cells)
        } else {
            match self.resolve(query, sdc, PinUse::LeafOnly)? {
                PathObjects::Cells(cells) => DerateObjects::Instances(cells),
                PathObjects::Nets(nets) => DerateObjects::Nets(nets),
                objects => {
                    let what = match objects {
                        PathObjects::Ports(_) => "a list of ports",
                        PathObjects::Pins(_) => "a list of pins",
                        _ => "a list of clocks",
                    };
                    return Err(unsupported_derate(command, span, what));
                }
            }
        };
        Ok((objects, span))
    }

    /// Reads a dimensionless factor, its analysis, optional path and kind
    /// flags, and at most one object list.
    fn set_timing_derate(
        &mut self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
    ) -> Result<(), SdcError> {
        const VARIATIONS: &str = "-early and -late";
        let mut variation: Option<(Token<'a>, Bound)> = None;
        let mut paths: Vec<&'a str> = Vec::new();
        let mut delays: Vec<&'a str> = Vec::new();
        let mut flags: Vec<Token<'a>> = Vec::new();
        let mut number: Option<Token<'a>> = None;
        let mut list = None;
        let end = loop {
            let token = self.bump_argument(false)?;
            match token.kind {
                TokenKind::Word if is_flag(token.text) => match token.text {
                    "-early" => {
                        one_of(&mut variation, token, command.text, VARIATIONS, Bound::Min)?
                    }
                    "-late" => one_of(&mut variation, token, command.text, VARIATIONS, Bound::Max)?,
                    "-clock" | "-data" => once(&mut paths, &token.text[1..], command, token)?,
                    "-cell_delay" | "-net_delay" | "-cell_check" => {
                        once(&mut delays, &token.text[1..], command, token)?;
                        flags.push(token);
                    }
                    _ => return Err(unknown_flag(command.text, token)),
                },
                TokenKind::LBracket => {
                    let (objects, span) = self.derate_query(token, command, sdc)?;
                    if list.replace(objects).is_some() {
                        return Err(unsupported_derate(command, span, "a second object list"));
                    }
                }
                TokenKind::Word | TokenKind::String | TokenKind::Brace => {
                    if number.replace(token).is_some() {
                        return Err(unsupported_derate(
                            command,
                            token.span,
                            "an object named outside a derate query",
                        ));
                    }
                }
                TokenKind::End | TokenKind::Eof => break token,
                TokenKind::RBracket | TokenKind::RBrace => {
                    return Err(unexpected("an argument", token))
                }
            }
        };
        let (_, bound) = variation.ok_or_else(|| unexpected("-early or -late", end))?;
        let number = number.ok_or_else(|| unexpected("a derate factor", end))?;
        let factor = factor(number.text, number.span)?;
        let clock = paths.contains(&"clock");
        let data = paths.contains(&"data");
        let cell = delays.contains(&"cell_delay");
        let net = delays.contains(&"net_delay");
        let check = delays.contains(&"cell_check");
        let flag_span = |name: &str| {
            flags
                .iter()
                .find(|flag| &flag.text[1..] == name)
                .map_or(command.span, |flag| flag.span)
        };
        // A check is timed with the data paths: alone on the clock paths it
        // would set nothing.
        if check && !cell && !net && clock && !data {
            return Err(unsupported_derate(
                command,
                flag_span("cell_check"),
                "-cell_check on the clock paths alone",
            ));
        }
        let set = match list {
            None => {
                let mut set = Ok(());
                // Without a delay or a check named, both delays are.
                if cell || net || !check {
                    set = sdc.set_timing_derate(Some(bound), clock, data, cell, net, factor);
                }
                if check && (data || !clock) {
                    set = set.and_then(|()| sdc.set_timing_check_derate(Some(bound), factor));
                }
                set
            }
            Some(DerateObjects::Instances(_) | DerateObjects::LibCells(_)) if net => {
                return Err(unsupported_derate(
                    command,
                    flag_span("net_delay"),
                    "-net_delay on cells",
                ));
            }
            Some(DerateObjects::Instances(cells)) => sdc.set_cell_derate(
                &cells,
                Some(bound),
                clock,
                data,
                cell || !check,
                check,
                factor,
            ),
            Some(DerateObjects::LibCells(cells)) => {
                for (name, span) in cells {
                    sdc.set_lib_cell_derate(
                        name,
                        Some(bound),
                        clock,
                        data,
                        cell || !check,
                        check,
                        factor,
                    )
                    .map_err(|kind| {
                        let at = if matches!(kind, SdcErrorKind::UnknownLibCell { .. }) {
                            span
                        } else {
                            number.span
                        };
                        SdcError::new(at, kind)
                    })?;
                }
                Ok(())
            }
            Some(DerateObjects::Nets(nets)) => {
                for (named, name, what) in [
                    (cell, "cell_delay", "-cell_delay on nets"),
                    (check, "cell_check", "-cell_check on nets"),
                ] {
                    if named {
                        return Err(unsupported_derate(command, flag_span(name), what));
                    }
                }
                sdc.set_net_derate(&nets, Some(bound), clock, data, factor)
            }
        };
        set.map_err(|kind| SdcError::new(number.span, kind))
    }

    /// Reads `set_false_path`, `set_multicycle_path`, `set_max_delay` and
    /// `set_min_delay`, the timing exceptions: the paths they name, with
    /// their qualifiers, and for three of them one number.
    fn exception(
        &self,
        sdc: &mut Constraints<'n>,
        command: Token<'a>,
        args: Vec<Arg<'a>>,
        end: Token<'a>,
    ) -> Result<(), SdcError> {
        // What the number of the command is called, where it has one.
        let takes = match command.text {
            "set_false_path" => None,
            "set_multicycle_path" => Some("a path multiplier"),
            _ => Some("a delay"),
        };
        let mut through: Vec<Selector> = Vec::new();
        let (mut from, mut to, mut reference) = (None, None, None);
        let mut checks: Vec<Checks> = Vec::new();
        let mut edges: Vec<Edge> = Vec::new();
        let mut number: Option<Token<'a>> = None;
        let mut at = 0;
        while at < args.len() {
            match &args[at] {
                Arg::Flag(flag) => match (command.text, flag.text) {
                    (_, "-from" | "-rise_from" | "-fall_from") => {
                        let selector = selector(*flag, args.get(at + 1), end)?;
                        one_of(
                            &mut from,
                            *flag,
                            command.text,
                            "-from, -rise_from and -fall_from",
                            selector,
                        )?;
                        at += 1;
                    }
                    (_, "-through" | "-rise_through" | "-fall_through") => {
                        through.push(selector(*flag, args.get(at + 1), end)?);
                        at += 1;
                    }
                    (_, "-to" | "-rise_to" | "-fall_to") => {
                        let selector = selector(*flag, args.get(at + 1), end)?;
                        one_of(
                            &mut to,
                            *flag,
                            command.text,
                            "-to, -rise_to and -fall_to",
                            selector,
                        )?;
                        at += 1;
                    }
                    ("set_false_path" | "set_multicycle_path", "-setup") => {
                        once(&mut checks, Checks::Setup, command, *flag)?;
                    }
                    ("set_false_path" | "set_multicycle_path", "-hold") => {
                        once(&mut checks, Checks::Hold, command, *flag)?;
                    }
                    (_, "-rise") => once(&mut edges, Edge::Rise, command, *flag)?,
                    (_, "-fall") => once(&mut edges, Edge::Fall, command, *flag)?,
                    ("set_multicycle_path", "-start" | "-end") => {
                        let which = if flag.text == "-start" {
                            Reference::Start
                        } else {
                            Reference::End
                        };
                        one_of(
                            &mut reference,
                            *flag,
                            command.text,
                            "-start and -end",
                            which,
                        )?;
                    }
                    _ => return Err(unknown_flag(command.text, *flag)),
                },
                Arg::Literal(token) => {
                    // The number of the command, where it takes one and has
                    // none yet.
                    if number.is_none() && takes.is_some() {
                        number = Some(*token);
                    } else {
                        let expected = if takes.is_some() {
                            "the end of the command, which takes one number"
                        } else {
                            "a flag, or the end of the command"
                        };
                        return Err(unexpected(expected, *token));
                    }
                }
                Arg::Query { span, .. } => {
                    return Err(SdcError::new(
                        *span,
                        SdcErrorKind::Unexpected {
                            expected: "a flag, such as -from, -through or -to".to_owned(),
                            found: "a query".to_owned(),
                        },
                    ));
                }
            }
            at += 1;
        }
        let path = Path {
            from: from.map(|(_, selector)| selector),
            through,
            to: to.map(|(_, selector)| selector),
        };
        if !path.has_selector() {
            return Err(unexpected(
                "a path selector, such as -from, -through or -to",
                end,
            ));
        }
        let edge = match edges.as_slice() {
            [edge] => Some(*edge),
            _ => None,
        };
        let checks = match checks.as_slice() {
            [checks] => *checks,
            _ => Checks::Both,
        };
        let found = match command.text {
            "set_false_path" => sdc.set_false_path(FalsePath { path, checks, edge }),
            "set_multicycle_path" => {
                let token = number.ok_or_else(|| unexpected("a path multiplier", end))?;
                let multiplier: u32 = token.text.parse().map_err(|_| {
                    SdcError::new(
                        token.span,
                        SdcErrorKind::InvalidMultiplier {
                            text: token.text.to_owned(),
                        },
                    )
                })?;
                sdc.set_multicycle_path(MulticyclePath {
                    path,
                    checks,
                    edge,
                    reference: reference.map(|(_, which)| which),
                    multiplier,
                })
            }
            _ => {
                let token = number.ok_or_else(|| unexpected("a delay", end))?;
                let value = self.number(token.text, Quantity::Time, token.span)?;
                let bound = PathDelayBound { path, edge, value };
                if command.text == "set_max_delay" {
                    sdc.set_max_delay(bound)
                } else {
                    sdc.set_min_delay(bound)
                }
            }
        };
        found.map_err(|kind| {
            // What the command writes and the model refuses is at its number.
            let span = match kind {
                SdcErrorKind::InvalidMultiplier { .. } | SdcErrorKind::NotANumber { .. } => {
                    number.map_or(command.span, |token| token.span)
                }
                _ => command.span,
            };
            SdcError::new(span, kind)
        })
    }
}

/// Selects the sweeps to which a latency applies. Chronos pairs minimum
/// conditions with early arrivals, and maximum conditions with late arrivals.
fn latency_bound(
    source: bool,
    condition: Option<(Token<'_>, Bound)>,
    variation: Option<(Token<'_>, Bound)>,
) -> Result<Option<Bound>, SdcError> {
    let Some((flag, arrival)) = variation else {
        return Ok(condition.map(|(_, bound)| bound));
    };
    if !source {
        return Err(unexpected("-source with -early or -late", flag));
    }
    if let Some((other, bound)) = condition {
        if bound != arrival {
            let last = if flag.span.start.offset > other.span.start.offset {
                flag
            } else {
                other
            };
            return Err(unexpected(
                "a source latency for -min -early or -max -late",
                last,
            ));
        }
    }
    Ok(Some(arrival))
}

/// Takes the number of a command that takes one number and one query,
/// and its query, in either order. A number or a query beyond the two is
/// an error at its token.
fn number_or_query<'a, 'p>(
    arg: &'p Arg<'a>,
    number: &mut Option<Token<'a>>,
    objects: &mut Option<(&'p PathObjects, Span)>,
) -> Result<(), SdcError> {
    match arg {
        Arg::Literal(token) => {
            if number.is_none() {
                *number = Some(*token);
                return Ok(());
            }
            let expected = if objects.is_none() {
                "an object query, such as [get_ports ...]"
            } else {
                "the end of the command, which takes one number and one query"
            };
            Err(unexpected(expected, *token))
        }
        Arg::Query {
            objects: found,
            span,
        } => {
            if objects.is_none() {
                *objects = Some((found, *span));
                return Ok(());
            }
            Err(SdcError::new(
                *span,
                SdcErrorKind::Unexpected {
                    expected: if number.is_none() {
                        "a number"
                    } else {
                        "the end of the command, which takes one number and one query"
                    }
                    .to_owned(),
                    found: "a second query".to_owned(),
                },
            ))
        }
        Arg::Flag(token) => Err(unexpected("a number or an object query", *token)),
    }
}

/// `text` as a dimensionless factor: a finite decimal that the units of the
/// library do not scale, unlike [`Reader::number`].
fn factor(text: &str, span: Span) -> Result<f64, SdcError> {
    is_number(text)
        .then(|| text.parse::<f64>().ok())
        .flatten()
        .filter(|value| value.is_finite())
        .ok_or_else(|| {
            SdcError::new(
                span,
                SdcErrorKind::NotANumber {
                    text: text.to_owned(),
                },
            )
        })
}

/// Where a problem found by `set_input_delay` and the commands shaped like
/// it lies.
fn constrain_span(
    kind: &SdcErrorKind,
    command: Token<'_>,
    clock: Option<(&str, Span)>,
    number: Token<'_>,
    objects: Span,
) -> Span {
    match kind {
        SdcErrorKind::UnknownClock { .. } => clock.map_or(command.span, |(_, span)| span),
        SdcErrorKind::NotANumber { .. } => number.span,
        _ => objects,
    }
}

/// Net bit names (also used for ports and clocks derived from them)
/// are separated by white space, except that a name which starts with a
/// backslash, an escaped identifier, takes the one white space character
/// after it as its own, since that is what ends such an identifier in
/// Verilog and [`BitNet::name`](crate::netlist::BitNet::name) keeps it.
fn bit_names(text: &str) -> Vec<&str> {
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

/// Whether an object called `name` is the one a query names as `written`: by
/// its linked spelling, or by an escaped identifier written without the space
/// that ends it.
fn is_named(name: &str, written: &str) -> bool {
    name == written || (written.starts_with('\\') && name == format!("{written} "))
}

/// The objects that the names in `args` resolve to through `find`, each once
/// and in the order they are named. A query names at least one object.
fn named<'t, T: PartialEq, I: IntoIterator<Item = &'t str>>(
    args: &[Token<'t>],
    close: Token<'t>,
    expected: &str,
    split: fn(&'t str) -> I,
    mut find: impl FnMut(&str, Token<'t>) -> Result<T, SdcError>,
) -> Result<Vec<T>, SdcError> {
    let mut found = Vec::new();
    visit_names(args, close, expected, split, |name, token| {
        let object = find(name, token)?;
        if !found.contains(&object) {
            found.push(object);
        }
        Ok(())
    })?;
    Ok(found)
}

/// Visits each written name with the token that supplies its source span.
fn visit_names<'t, I: IntoIterator<Item = &'t str>>(
    args: &[Token<'t>],
    close: Token<'t>,
    expected: &str,
    split: fn(&'t str) -> I,
    mut visit: impl FnMut(&'t str, Token<'t>) -> Result<(), SdcError>,
) -> Result<(), SdcError> {
    let mut any = false;
    for &token in args {
        for name in split(token.text) {
            any = true;
            visit(name, token)?;
        }
    }
    if !any {
        return Err(unexpected(expected, args.last().copied().unwrap_or(close)));
    }
    Ok(())
}

/// The selector that follows `flag`: the objects of its query, and the edge
/// the flag names.
fn selector<'a>(
    flag: Token<'a>,
    next: Option<&'a Arg<'_>>,
    end: Token<'a>,
) -> Result<Selector, SdcError> {
    let objects = objects_after(next, end)?;
    Ok(Selector {
        objects: objects.clone(),
        edge: edge_of(flag.text),
    })
}

/// The edge a selector flag names, if it names one.
fn edge_of(flag: &str) -> Option<Edge> {
    match flag {
        "-rise_from" | "-rise_through" | "-rise_to" => Some(Edge::Rise),
        "-fall_from" | "-fall_through" | "-fall_to" => Some(Edge::Fall),
        _ => None,
    }
}

/// The objects of the query that follows a flag which takes one.
fn objects_after<'a>(
    next: Option<&'a Arg<'_>>,
    end: Token<'_>,
) -> Result<&'a PathObjects, SdcError> {
    const EXPECTED: &str = "an object query, such as [get_ports ...]";
    match next {
        Some(Arg::Query { objects, .. }) => Ok(objects),
        Some(Arg::Flag(token) | Arg::Literal(token)) => Err(unexpected(EXPECTED, *token)),
        None => Err(unexpected(EXPECTED, end)),
    }
}

/// Whether the query after `previous` names the objects of a selector of a
/// timing exception, where a list of queries is read.
fn is_selector(command: &str, previous: Option<&Arg<'_>>) -> bool {
    matches!(
        command,
        "set_false_path" | "set_multicycle_path" | "set_max_delay" | "set_min_delay"
    ) && matches!(
        previous,
        Some(Arg::Flag(flag)) if matches!(
            flag.text,
            "-from" | "-rise_from" | "-fall_from"
                | "-through" | "-rise_through" | "-fall_through"
                | "-to" | "-rise_to" | "-fall_to"
        )
    )
}

/// Sets `slot` to `value`, unless a flag of the same family set it first: the
/// same flag twice is a duplicate, and two different ones conflict.
fn one_of<'a, T>(
    slot: &mut Option<(Token<'a>, T)>,
    flag: Token<'a>,
    command: &str,
    family: &str,
    value: T,
) -> Result<(), SdcError> {
    if let Some((before, _)) = slot {
        return Err(if before.text == flag.text {
            duplicate_flag(command, flag)
        } else {
            SdcError::new(
                flag.span,
                SdcErrorKind::Unexpected {
                    expected: format!("one of {family}, not both"),
                    found: describe(flag),
                },
            )
        });
    }
    *slot = Some((flag, value));
    Ok(())
}

/// How the objects a query resolved to are named in an error message.
fn resolved(objects: &PathObjects) -> &'static str {
    match objects {
        PathObjects::Nets(_) | PathObjects::Ports(_) => "a query for ports or nets",
        PathObjects::Clocks(_) => "a query for clocks",
        PathObjects::Cells(_) => "a query for cells",
        PathObjects::Pins(_) => "a query for pins",
        PathObjects::Any(_) => "a list of queries",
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
    piece(src, token, name, 0, name.len())
}

/// The span of `len` bytes that start `from` bytes into `name`, which is one
/// white-space-separated piece of the text of `token`.
fn piece(src: &str, token: Token<'_>, name: &str, from: usize, len: usize) -> Span {
    let quoted = usize::from(matches!(token.kind, TokenKind::String | TokenKind::Brace));
    let at = token.span.start.offset
        + quoted
        + (name.as_ptr() as usize - token.text.as_ptr() as usize)
        + from;
    let start = token.span.start.after(&src[token.span.start.offset..at]);
    Span::new(start, start.after(&src[at..at + len]))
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

/// The one port or pin a query of `create_generated_clock` names.
fn one_terminal(objects: &PathObjects, span: Span) -> Result<Terminal, SdcError> {
    let found = match objects {
        PathObjects::Ports(ports) if ports.len() == 1 => Some(Terminal::Port(ports[0])),
        PathObjects::Pins(pins) if pins.len() == 1 => Some(pins[0]),
        _ => None,
    };
    found.ok_or_else(|| {
        SdcError::new(
            span,
            SdcErrorKind::Unexpected {
                expected: "a query for one port or pin".to_owned(),
                found: match objects {
                    PathObjects::Ports(_) => "a query for several ports or none".to_owned(),
                    PathObjects::Pins(_) => "a query for several pins or none".to_owned(),
                    _ => resolved(objects).to_owned(),
                },
            },
        )
    })
}

fn second_argument(what: &str, span: Span) -> SdcError {
    SdcError::new(
        span,
        SdcErrorKind::Unexpected {
            expected: format!("{what} once"),
            found: "a second query".to_owned(),
        },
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

fn unsupported_derate(command: Token<'_>, span: Span, what: &'static str) -> SdcError {
    SdcError::new(
        span,
        SdcErrorKind::UnsupportedDerate {
            command: command.text.to_owned(),
            what,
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
