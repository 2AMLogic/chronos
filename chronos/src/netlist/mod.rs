//! Structural Verilog netlist front end: a reader for the gate-level subset
//! of the published Verilog hardware description language (IEEE 1364) and the
//! typed module it builds.
//!
//! [`parse`] reads `module` / `endmodule`, a port list in either style — plain
//! port names whose `input`, `output` and `inout` declarations follow in the
//! module body, or those declarations inside the list — `wire` declarations
//! with an optional bit range, and instances with named port connections,
//! `.A(n1)`, where a connection is a net or one bit of a bus. Line and block
//! comments are skipped, compiler directives are skipped and not interpreted,
//! and an escaped identifier, `\name `, names what its text says. Nothing else
//! is read: behavioural constructs, `assign`, parameters and positional
//! connections are reported, never guessed.
//!
//! [`link`] is the stage that resolves a [`Module`] against a
//! [`Library`](crate::liberty::Library): each instance to a cell, each
//! connection to a library pin and a net bit, and from those the driver and the
//! loads of every net.

mod lexer;
mod link;

use std::collections::HashMap;

use lexer::{Token, TokenKind};

pub use crate::liberty::Direction;
use crate::liberty::ParseError;
pub use crate::liberty::{Pos, Span};
pub use link::{link, BitNet, CellInstance, InstancePin, LinkError, NetId, Netlist, Terminal};

/// The reserved words of the language that this reader knows, sorted.
const KEYWORDS: &[&str] = &[
    "always",
    "and",
    "assign",
    "begin",
    "buf",
    "case",
    "defparam",
    "else",
    "end",
    "endfunction",
    "endgenerate",
    "endmodule",
    "endspecify",
    "endtask",
    "for",
    "function",
    "generate",
    "genvar",
    "if",
    "initial",
    "inout",
    "input",
    "integer",
    "localparam",
    "module",
    "nand",
    "nor",
    "not",
    "or",
    "output",
    "parameter",
    "real",
    "reg",
    "signed",
    "specify",
    "supply0",
    "supply1",
    "task",
    "time",
    "tri",
    "tri0",
    "tri1",
    "triand",
    "trior",
    "wand",
    "wire",
    "wor",
    "xnor",
    "xor",
];

/// A bit range, `[msb:lsb]`, of a bus port or net.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    /// The index on the left of the colon.
    pub msb: u32,
    /// The index on the right of the colon.
    pub lsb: u32,
    /// From `[` to `]`.
    pub span: Span,
}

impl Range {
    /// Whether `index` is a bit of the range, whichever way it runs.
    pub fn contains(self, index: u32) -> bool {
        index >= self.msb.min(self.lsb) && index <= self.msb.max(self.lsb)
    }
}

/// A parsed file: its modules in source order.
///
/// A gate-level netlist holds one module; a file with more keeps them all
/// here, and [`link`] resolves whichever is the top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Design<'a> {
    pub modules: Vec<Module<'a>>,
    /// The whole input, from the first byte to the end of the last.
    pub span: Span,
}

impl<'a> Design<'a> {
    /// The module called `name`.
    pub fn module<'s>(&'s self, name: &str) -> Option<&'s Module<'a>> {
        self.modules.iter().find(|module| module.name == name)
    }
}

/// A module: its ports, its nets and its instances, each in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module<'a> {
    /// The name after `module`.
    pub name: &'a str,
    pub name_span: Span,
    /// The ports in the order of the port list.
    pub ports: Vec<Port<'a>>,
    /// The nets declared with `wire`, in source order. A port without a
    /// `wire` declaration is a net of its own and is not repeated here.
    pub nets: Vec<Net<'a>>,
    /// The instances, in source order.
    pub instances: Vec<Instance<'a>>,
    /// From `module` to the end of `endmodule`.
    pub span: Span,
}

impl<'a> Module<'a> {
    /// The port called `name`.
    pub fn port(&self, name: &str) -> Option<&Port<'a>> {
        self.ports.iter().find(|port| port.name == name)
    }

    /// The net called `name`.
    pub fn net(&self, name: &str) -> Option<&Net<'a>> {
        self.nets.iter().find(|net| net.name == name)
    }

    /// The instance called `name`.
    pub fn instance(&self, name: &str) -> Option<&Instance<'a>> {
        self.instances.iter().find(|instance| instance.name == name)
    }
}

/// A port of a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port<'a> {
    /// The port name in the port list.
    pub name: &'a str,
    pub name_span: Span,
    /// `input`, `output` or `inout`.
    pub direction: Direction,
    /// The range of a bus port, or `None` for a single bit.
    pub range: Option<Range>,
    /// The declaration that gave the port its direction: from the keyword to
    /// the `;` in the module body, or, for a declaration inside the port
    /// list, up to the name.
    pub span: Span,
}

/// A net declared with `wire`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Net<'a> {
    pub name: &'a str,
    pub name_span: Span,
    /// The range of a bus, or `None` for a single bit.
    pub range: Option<Range>,
    /// From `wire` to the `;`.
    pub span: Span,
}

/// An instance of a cell, with its connections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance<'a> {
    /// The instance name.
    pub name: &'a str,
    pub name_span: Span,
    /// The cell name, which [`link`] resolves to a library cell.
    pub cell: &'a str,
    pub cell_span: Span,
    /// The named port connections, in source order.
    pub connections: Vec<Connection<'a>>,
    /// From the cell name to the `;`.
    pub span: Span,
}

/// A named port connection, `.pin ( net )`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection<'a> {
    /// The pin name after the `.`.
    pub pin: &'a str,
    pub pin_span: Span,
    /// The net it is tied to, or `None` for a connection left open, `.A ( )`.
    pub net: Option<BitRef<'a>>,
    /// From `.` to the closing `)`.
    pub span: Span,
}

/// A net named in a connection: a whole scalar net or one bit of a bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitRef<'a> {
    pub name: &'a str,
    pub name_span: Span,
    /// The bit selected, `[index]`, or `None` for the net as written.
    pub index: Option<u32>,
    /// From the name to the `]`, if any.
    pub span: Span,
}

/// Parses a Verilog file into its modules.
///
/// # Errors
///
/// Returns a [`ParseError`] carrying the span of the offending token when the
/// input is not in the subset read here: an unterminated comment or string, a
/// module without its `endmodule`, a missing `;` or a stray parenthesis, a
/// construct that is not read, a port without a direction, or a port, net or
/// instance named twice. The input is never panicked on.
///
/// # Examples
///
/// ```
/// use chronos::netlist::{parse, Direction};
///
/// let src = "module top (a, b);\n  input a;\n  output b;\n  wire [1:0] n;\n  INV u1 ( .A(a), .ZN(b) );\nendmodule\n";
///
/// let design = parse(src)?;
/// let module = design.module("top").expect("the module");
/// assert_eq!(module.name, "top");
/// assert_eq!((module.ports[0].name, module.ports[0].direction), ("a", Direction::Input));
/// assert_eq!((module.nets[0].name, module.nets[0].range.map(|r| (r.msb, r.lsb))), ("n", Some((1, 0))));
/// assert_eq!((module.instances[0].cell, module.instances[0].connections[1].pin), ("INV", "ZN"));
///
/// let broken = "module top (a; input a; endmodule";
/// assert!(parse(broken).is_err());
/// # Ok::<(), chronos::liberty::ParseError>(())
/// ```
pub fn parse(src: &str) -> Result<Design<'_>, ParseError> {
    Parser {
        tokens: lexer::tokenize(src)?,
        next: 0,
    }
    .parse_design()
}

/// The whole token stream of a file, with the token to read next.
struct Parser<'a> {
    tokens: Vec<Token<'a>>,
    next: usize,
}

/// A port whose direction may still be missing.
struct PendingPort<'a> {
    name: &'a str,
    name_span: Span,
    range: Option<Range>,
    span: Span,
    direction: Option<Direction>,
}

/// A module while it is being read, with an index of every name so far, so
/// that a second declaration of a name is reported where it is written.
struct Builder<'a> {
    name: &'a str,
    name_span: Span,
    ports: Vec<PendingPort<'a>>,
    nets: Vec<Net<'a>>,
    instances: Vec<Instance<'a>>,
    port_index: HashMap<&'a str, usize>,
    net_index: HashMap<&'a str, usize>,
    instance_index: HashMap<&'a str, usize>,
}

impl<'a> Builder<'a> {
    fn new(name: Token<'a>) -> Self {
        Builder {
            name: name.text,
            name_span: name.span,
            ports: Vec::new(),
            nets: Vec::new(),
            instances: Vec::new(),
            port_index: HashMap::new(),
            net_index: HashMap::new(),
            instance_index: HashMap::new(),
        }
    }

    /// A port of the port list, with its direction when the list declares it.
    fn add_port(
        &mut self,
        name: Token<'a>,
        direction: Option<Direction>,
        range: Option<Range>,
        span: Span,
    ) -> Result<(), ParseError> {
        if self.port_index.contains_key(name.text) {
            return Err(ParseError::new(
                name.span,
                format!("port '{}' appears twice in the port list", name.text),
            ));
        }
        self.port_index.insert(name.text, self.ports.len());
        self.ports.push(PendingPort {
            name: name.text,
            name_span: name.span,
            range,
            span,
            direction,
        });
        Ok(())
    }

    /// The ports of an `input`, `output` or `inout` declaration of the body.
    fn declare_ports(
        &mut self,
        direction: Direction,
        keyword: &'static str,
        range: Option<Range>,
        names: Vec<Token<'a>>,
        span: Span,
    ) -> Result<(), ParseError> {
        for name in names {
            let port = match self.port_index.get(name.text) {
                Some(&port) => port,
                None => {
                    return Err(ParseError::new(
                        name.span,
                        format!(
                            "'{0}' is declared as {keyword} but is not in the port list",
                            name.text
                        ),
                    ));
                }
            };
            let port = &mut self.ports[port];
            if port.direction.is_some() {
                return Err(ParseError::new(
                    name.span,
                    format!("port '{}' has two port declarations", name.text),
                ));
            }
            port.direction = Some(direction);
            port.range = range;
            port.span = span;
        }
        Ok(())
    }

    /// The nets of a `wire` declaration.
    fn declare_nets(
        &mut self,
        range: Option<Range>,
        names: Vec<Token<'a>>,
        span: Span,
    ) -> Result<(), ParseError> {
        for name in names {
            if self.net_index.contains_key(name.text) {
                return Err(ParseError::new(
                    name.span,
                    format!("net '{}' is declared twice", name.text),
                ));
            }
            if let Some(&port) = self.port_index.get(name.text) {
                if self.ports[port].range != range {
                    return Err(ParseError::new(
                        name.span,
                        format!("net '{}' does not match the range of its port", name.text),
                    ));
                }
            }
            self.net_index.insert(name.text, self.nets.len());
            self.nets.push(Net {
                name: name.text,
                name_span: name.span,
                range,
                span,
            });
        }
        Ok(())
    }

    fn add_instance(&mut self, instance: Instance<'a>) -> Result<(), ParseError> {
        if self.instance_index.contains_key(instance.name) {
            return Err(ParseError::new(
                instance.name_span,
                format!("instance '{}' is declared twice", instance.name),
            ));
        }
        self.instance_index
            .insert(instance.name, self.instances.len());
        self.instances.push(instance);
        Ok(())
    }

    /// The module, once every port has its direction.
    fn finish(self, span: Span) -> Result<Module<'a>, ParseError> {
        let ports = self
            .ports
            .into_iter()
            .map(|port| match port.direction {
                Some(direction) => Ok(Port {
                    name: port.name,
                    name_span: port.name_span,
                    direction,
                    range: port.range,
                    span: port.span,
                }),
                None => Err(ParseError::new(
                    port.name_span,
                    format!(
                        "port '{}' has no input, output or inout declaration",
                        port.name
                    ),
                )),
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Module {
            name: self.name,
            name_span: self.name_span,
            ports,
            nets: self.nets,
            instances: self.instances,
            span,
        })
    }
}

impl<'a> Parser<'a> {
    /// The token to read next, which is the end of input once all others were read.
    fn peek(&self) -> Token<'a> {
        self.tokens.get(self.next).copied().unwrap_or(Token::END)
    }

    /// Reads the next token, or the end of input again if it was already reached.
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

    fn at_keyword(&self, keyword: &str) -> bool {
        let token = self.peek();
        token.kind == TokenKind::Ident && token.text == keyword
    }

    /// Reads the keyword `keyword` if it is next, and says whether it was.
    fn accept_keyword(&mut self, keyword: &str) -> bool {
        if self.at_keyword(keyword) {
            self.bump();
            true
        } else {
            false
        }
    }

    /// Reads the next token, which must be of `kind`; otherwise reports it in place of `what`.
    fn require(&mut self, kind: TokenKind, what: &str) -> Result<Token<'a>, ParseError> {
        let token = self.peek();
        if token.kind == kind {
            Ok(self.bump())
        } else {
            Err(expected(what, token))
        }
    }

    /// The port direction keyword that is next, if one is.
    fn direction(&self) -> Option<(Direction, &'static str)> {
        let token = self.peek();
        if token.kind != TokenKind::Ident {
            return None;
        }
        match token.text {
            "input" => Some((Direction::Input, "input")),
            "output" => Some((Direction::Output, "output")),
            "inout" => Some((Direction::Inout, "inout")),
            _ => None,
        }
    }

    /// Reads a name: a simple identifier that is not a reserved word, or an
    /// escaped identifier.
    fn name(&mut self, what: &str) -> Result<Token<'a>, ParseError> {
        let token = self.peek();
        match token.kind {
            TokenKind::Escaped => Ok(self.bump()),
            TokenKind::Ident if is_keyword(token.text) => Err(ParseError::new(
                token.span,
                format!("expected {what}, found the reserved word '{}'", token.text),
            )),
            TokenKind::Ident => Ok(self.bump()),
            _ => Err(expected(what, token)),
        }
    }

    /// Reads one name or more, separated by commas.
    fn names(&mut self, what: &str) -> Result<Vec<Token<'a>>, ParseError> {
        let mut names = vec![self.name(what)?];
        while self.peek().kind == TokenKind::Comma {
            self.bump();
            names.push(self.name(what)?);
        }
        Ok(names)
    }

    /// Reads `[msb:lsb]` if it is next.
    fn range(&mut self) -> Result<Option<Range>, ParseError> {
        if self.peek().kind != TokenKind::LBracket {
            return Ok(None);
        }
        let open = self.bump();
        let msb = self.index()?;
        self.require(TokenKind::Colon, "':' in a bit range")?;
        let lsb = self.index()?;
        let close = self.require(TokenKind::RBracket, "']' after a bit range")?;
        Ok(Some(Range {
            msb,
            lsb,
            span: Span::new(open.span.start, close.span.end),
        }))
    }

    /// Reads a bit index or range bound: a decimal integer.
    fn index(&mut self) -> Result<u32, ParseError> {
        let token = self.peek();
        if token.kind != TokenKind::Number {
            return Err(expected("a decimal bit index", token));
        }
        let digits: String = token.text.chars().filter(|c| *c != '_').collect();
        if !digits.chars().all(|c| c.is_ascii_digit()) {
            return Err(ParseError::new(
                token.span,
                format!(
                    "expected a decimal bit index, found the number {}",
                    token.text
                ),
            ));
        }
        digits
            .parse::<u32>()
            .inspect(|_| {
                self.bump();
            })
            .map_err(|_| {
                ParseError::new(token.span, format!("bit index {} is too large", token.text))
            })
    }

    /// Reads a net named in a connection: a name, optionally with a bit select.
    fn bit_ref(&mut self) -> Result<BitRef<'a>, ParseError> {
        let name = self.name("a net name")?;
        let mut index = None;
        let mut end = name.span.end;
        if self.peek().kind == TokenKind::LBracket {
            self.bump();
            index = Some(self.index()?);
            end = self
                .require(TokenKind::RBracket, "']' after a bit select")?
                .span
                .end;
        }
        Ok(BitRef {
            name: name.text,
            name_span: name.span,
            index,
            span: Span::new(name.span.start, end),
        })
    }

    fn parse_design(&mut self) -> Result<Design<'a>, ParseError> {
        let mut modules = Vec::new();
        while !self.at_end() {
            modules.push(self.parse_module()?);
        }
        let end = self.peek();
        if modules.is_empty() {
            return Err(expected("'module'", end));
        }
        Ok(Design {
            modules,
            span: Span::new(Pos::START, end.span.end),
        })
    }

    fn parse_module(&mut self) -> Result<Module<'a>, ParseError> {
        let next = self.peek();
        if next.kind != TokenKind::Ident || next.text != "module" {
            return Err(expected("'module'", next));
        }
        let keyword = self.bump();
        let name = self.name("a module name")?;
        let mut builder = Builder::new(name);
        if self.peek().kind == TokenKind::LParen {
            self.bump();
            self.parse_port_list(&mut builder)?;
            self.require(TokenKind::RParen, "')' after the port list")?;
        }
        self.require(TokenKind::Semi, "';' after the module header")?;
        while !self.at_keyword("endmodule") {
            let token = self.peek();
            if token.kind == TokenKind::Eof {
                return Err(ParseError::new(
                    token.span,
                    format!(
                        "unclosed module '{}' (opened at {}): expected 'endmodule', found {}",
                        name.text,
                        name.span.start,
                        describe(token)
                    ),
                ));
            }
            self.parse_item(&mut builder)?;
        }
        let end = self.bump();
        builder.finish(Span::new(keyword.span.start, end.span.end))
    }

    /// Reads the port list after its `(`, up to the `)` that is left unread.
    fn parse_port_list(&mut self, builder: &mut Builder<'a>) -> Result<(), ParseError> {
        if self.direction().is_some() {
            let mut direction = None;
            loop {
                let start = self.peek().span.start;
                if let Some((found, _)) = self.direction() {
                    self.bump();
                    self.accept_keyword("wire");
                    direction = Some(found);
                }
                let range = self.range()?;
                let name = self.name("a port name")?;
                let span = Span::new(start, name.span.end);
                builder.add_port(name, direction, range, span)?;
                if self.peek().kind != TokenKind::Comma {
                    return Ok(());
                }
                self.bump();
            }
        }
        if self.peek().kind == TokenKind::RParen {
            return Ok(());
        }
        for name in self.names("a port name")? {
            let span = name.span;
            builder.add_port(name, None, None, span)?;
        }
        Ok(())
    }

    fn parse_item(&mut self, builder: &mut Builder<'a>) -> Result<(), ParseError> {
        if let Some((direction, keyword)) = self.direction() {
            let start = self.bump();
            self.accept_keyword("wire");
            let range = self.range()?;
            let names = self.names("a port name")?;
            let semi = self.require(TokenKind::Semi, "';' after the port declaration")?;
            return builder.declare_ports(
                direction,
                keyword,
                range,
                names,
                Span::new(start.span.start, semi.span.end),
            );
        }
        if self.at_keyword("wire") {
            let start = self.bump();
            let range = self.range()?;
            let names = self.names("a net name")?;
            let semi = self.require(TokenKind::Semi, "';' after the net declaration")?;
            return builder.declare_nets(range, names, Span::new(start.span.start, semi.span.end));
        }
        let token = self.peek();
        if !is_name(token) {
            return Err(expected(
                "a port or net declaration, an instance or 'endmodule'",
                token,
            ));
        }
        self.parse_instance(builder)
    }

    /// Reads an instance with named port connections, once its cell name is
    /// seen to be a name.
    fn parse_instance(&mut self, builder: &mut Builder<'a>) -> Result<(), ParseError> {
        let cell = self.bump();
        let name = self.name("an instance name")?;
        self.require(TokenKind::LParen, "'(' after the instance name")?;
        let mut connections = Vec::new();
        loop {
            match self.peek().kind {
                TokenKind::RParen => break,
                TokenKind::Comma => {
                    self.bump();
                    continue;
                }
                TokenKind::Dot => {}
                _ => {
                    return Err(expected(
                        "'.', starting a named port connection",
                        self.peek(),
                    ));
                }
            }
            let dot = self.bump();
            let pin = self.name("a pin name")?;
            self.require(TokenKind::LParen, "'(' after the pin name")?;
            let net = if self.peek().kind == TokenKind::RParen {
                None
            } else {
                Some(self.bit_ref()?)
            };
            let close = self.require(TokenKind::RParen, "')' after the connection")?;
            connections.push(Connection {
                pin: pin.text,
                pin_span: pin.span,
                net,
                span: Span::new(dot.span.start, close.span.end),
            });
        }
        self.require(TokenKind::RParen, "')' after the connections")?;
        let semi = self.require(TokenKind::Semi, "';' after the instance")?;
        builder.add_instance(Instance {
            name: name.text,
            name_span: name.span,
            cell: cell.text,
            cell_span: cell.span,
            connections,
            span: Span::new(cell.span.start, semi.span.end),
        })
    }
}

/// Whether `text` is a reserved word, which cannot name anything.
fn is_keyword(text: &str) -> bool {
    KEYWORDS.binary_search(&text).is_ok()
}

/// Whether `token` can name a module, a port, a net, a cell, an instance or a pin.
fn is_name(token: Token<'_>) -> bool {
    match token.kind {
        TokenKind::Escaped => true,
        TokenKind::Ident => !is_keyword(token.text),
        _ => false,
    }
}

/// The most characters of a token shown in an error message before it is cut off.
const SHOWN: usize = 40;

fn quoted(text: &str) -> String {
    let mut shown: String = text.chars().take(SHOWN).collect();
    if text.chars().nth(SHOWN).is_some() {
        shown.push_str("...");
    }
    format!("'{}'", shown)
}

/// How a token is named in an error message.
fn describe(token: Token<'_>) -> String {
    match token.kind {
        TokenKind::Eof => "end of input".to_owned(),
        TokenKind::Ident | TokenKind::Escaped => quoted(token.text),
        TokenKind::Number => format!("the number {}", token.text),
        TokenKind::String => "a string literal".to_owned(),
        TokenKind::LParen => "'('".to_owned(),
        TokenKind::RParen => "')'".to_owned(),
        TokenKind::LBracket => "'['".to_owned(),
        TokenKind::RBracket => "']'".to_owned(),
        TokenKind::Comma => "','".to_owned(),
        TokenKind::Semi => "';'".to_owned(),
        TokenKind::Colon => "':'".to_owned(),
        TokenKind::Dot => "'.'".to_owned(),
        TokenKind::Other(c) => format!("'{c}'"),
    }
}

/// An error saying that `what` was expected where `found` is.
fn expected(what: &str, found: Token<'_>) -> ParseError {
    ParseError::new(
        found.span,
        format!("expected {what}, found {}", describe(found)),
    )
}
