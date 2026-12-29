//! Structural Verilog netlist front end: a reader for the gate-level subset
//! of the published Verilog hardware description language (IEEE 1364) and the
//! typed module it builds.
//!
//! [`parse`] reads `module` / `endmodule`, a port list in either style — plain
//! port names whose `input`, `output` and `inout` declarations follow in the
//! module body, or those declarations inside the list — `wire` declarations
//! with an optional bit range, instances with named port connections, `.A(n1)`,
//! and continuous assignments, `assign y = a;`. A connection ties its pin to a
//! net — a scalar, or one bit of a bus, `.A(d[2])` — or to a constant literal,
//! `.D(1'h1)`. The left side of an assignment is a net: a scalar, one bit of a
//! bus, a part of one, `[msb:lsb]`, or a whole bus, or a concatenation of
//! nets, `{ hi, lo }`; its right side is a net written the same way, a
//! constant, or a concatenation of them, `{ a, b[3:0], 2'b01 }`. A constant
//! is a plain decimal number, which states 32 bits, or `size'value` in base
//! `b`, `o`, `d` or `h`, whose digits may be `x`, `z` or `?` and are truncated
//! to the size. Line and block comments are skipped. The reader accepts a
//! time scale between modules and rejects other directives and macro uses
//! with a source span. An escaped identifier, `\name `, names what its text
//! says. Nothing else is read: behavioural constructs, parameters and
//! positional connections are reported, never guessed, and so is a
//! concatenation inside another or on a pin.
//!
//! [`link`] is the stage that resolves a [`Module`] against a
//! [`Library`](crate::liberty::Library): each instance to a cell, each
//! connection to a library pin and a net bit or a constant, each assignment
//! bit by bit, and from those the driver and the loads of every net.
//! [`link_design`] does the same for a hierarchy of modules.

mod lexer;
mod link;

use std::collections::{HashMap, HashSet};

use lexer::{Token, TokenKind};

pub use crate::liberty::Direction;
use crate::liberty::ParseError;
pub use crate::liberty::{Pos, Span};
pub(crate) use link::{bit_name, HierarchicalPin};
pub use link::{
    link, link_design, BitNet, CellInstance, InstancePin, LinkError, NetId, Netlist, Terminal,
};

/// Verilog keywords (IEEE 1364-2005, Annex B), in lexical order.
const KEYWORDS: &[&str] = &[
    "always",
    "and",
    "assign",
    "automatic",
    "begin",
    "buf",
    "bufif0",
    "bufif1",
    "case",
    "casex",
    "casez",
    "cell",
    "cmos",
    "config",
    "deassign",
    "default",
    "defparam",
    "design",
    "disable",
    "edge",
    "else",
    "end",
    "endcase",
    "endconfig",
    "endfunction",
    "endgenerate",
    "endmodule",
    "endprimitive",
    "endspecify",
    "endtable",
    "endtask",
    "event",
    "for",
    "force",
    "forever",
    "fork",
    "function",
    "generate",
    "genvar",
    "highz0",
    "highz1",
    "if",
    "ifnone",
    "incdir",
    "include",
    "initial",
    "inout",
    "input",
    "instance",
    "integer",
    "join",
    "large",
    "liblist",
    "library",
    "localparam",
    "macromodule",
    "medium",
    "module",
    "nand",
    "negedge",
    "nmos",
    "nor",
    "noshowcancelled",
    "not",
    "notif0",
    "notif1",
    "or",
    "output",
    "parameter",
    "pmos",
    "posedge",
    "primitive",
    "pull0",
    "pull1",
    "pulldown",
    "pullup",
    "pulsestyle_ondetect",
    "pulsestyle_onevent",
    "rcmos",
    "real",
    "realtime",
    "reg",
    "release",
    "repeat",
    "rnmos",
    "rpmos",
    "rtran",
    "rtranif0",
    "rtranif1",
    "scalared",
    "showcancelled",
    "signed",
    "small",
    "specify",
    "specparam",
    "strong0",
    "strong1",
    "supply0",
    "supply1",
    "table",
    "task",
    "time",
    "tran",
    "tranif0",
    "tranif1",
    "tri",
    "tri0",
    "tri1",
    "triand",
    "trior",
    "trireg",
    "unsigned",
    "use",
    "uwire",
    "vectored",
    "wait",
    "wand",
    "weak0",
    "weak1",
    "while",
    "wire",
    "wor",
    "xnor",
    "xor",
];

/// A bit range, `[msb:lsb]`, of a bus port or net.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    /// The index on the left of the colon.
    pub msb: i64,
    /// The index on the right of the colon.
    pub lsb: i64,
    /// From `[` to `]`.
    pub span: Span,
}

impl Range {
    /// Whether `index` is a bit of the range, whichever way it runs.
    pub fn contains(self, index: i64) -> bool {
        index >= self.msb.min(self.lsb) && index <= self.msb.max(self.lsb)
    }

    /// The number of bits in the range, whichever way it runs.
    pub fn width(self) -> u128 {
        u128::from(self.msb.abs_diff(self.lsb)) + 1
    }
}

/// A parsed file: its modules in source order.
///
/// A flat netlist holds one module; a file with more keeps them all here.
/// [`link`] resolves one of them on its own, and [`link_design`] a top with
/// the modules it instantiates.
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

/// A module: its ports, its nets, its instances and its assignments, each in
/// source order.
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
    /// The continuous assignments, in source order.
    pub assigns: Vec<Assign<'a>>,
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
    /// The entire instantiation statement, shared by instances declared together.
    pub span: Span,
}

/// A named port connection, `.pin ( value )`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection<'a> {
    /// The pin name after the `.`.
    pub pin: &'a str,
    pub pin_span: Span,
    /// What the pin is tied to, or `None` for a connection left open, `.A ( )`.
    pub value: Option<Value<'a>>,
    /// From `.` to the closing `)`.
    pub span: Span,
}

/// A continuous assignment, `assign lhs = rhs;`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assign<'a> {
    /// The nets it drives, in the order it writes them: one alone, or the
    /// parts of a concatenation, `{ hi, lo }`.
    pub lhs: Vec<NetRef<'a>>,
    /// What drives them.
    pub rhs: Value<'a>,
    /// From `assign` to the `;`.
    pub span: Span,
}

/// What a named port connection ties its pin to, or what a continuous
/// assignment puts on its net: a net, a constant, or a concatenation of
/// them, `{ a, b[3:0], 2'b01 }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value<'a> {
    /// A net: the whole net, one bit of a bus or a part of one.
    Net(NetRef<'a>),
    /// A constant literal.
    Const(Constant),
    /// A concatenation of nets and constants, whose bits run from the first
    /// part to the last.
    Concat(Vec<Value<'a>>),
}

/// A constant literal: a plain decimal number, which states 32 bits, or
/// `size'value` with a base of `b`, `o`, `d` or `h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Constant {
    /// The number of bits the literal states.
    pub width: u32,
    /// The value of its digits, truncated to `width` bits, with every `x`,
    /// `z` and `?` digit read as 0.
    pub value: u128,
    /// The bits an `x`, `z` or `?` digit states, as a mask: the literal
    /// states no value for them.
    pub unknown: u128,
    /// Whether the literal is signed, `'s`, so that a wider net takes copies
    /// of its leftmost bit; a plain decimal number is.
    pub signed: bool,
    /// The whole literal.
    pub span: Span,
}

impl Constant {
    /// Whether the two constants state the same bits, their spans apart.
    pub fn same_value(&self, other: &Constant) -> bool {
        (self.width, self.value, self.unknown) == (other.width, other.value, other.unknown)
    }

    /// Whether an `x`, `z` or `?` digit states any bit of the constant.
    pub fn is_unknown(&self) -> bool {
        self.unknown != 0
    }

    /// Bit `index` of the constant, counting from the right, as a constant
    /// of one bit with the same span; `None` outside its width.
    pub fn bit(&self, index: u32) -> Option<Constant> {
        if index >= self.width {
            return None;
        }
        Some(Constant {
            width: 1,
            value: (self.value >> index) & 1,
            unknown: (self.unknown >> index) & 1,
            signed: false,
            span: self.span,
        })
    }

    /// Bit `index`, counting from the right, of the constant extended to a
    /// wider net: beyond its width, the leftmost bit of a signed literal and
    /// 0 for an unsigned literal.
    fn extended_bit(&self, index: usize) -> Constant {
        let last = self.width - 1;
        let within = u32::try_from(index)
            .ok()
            .filter(|&index| index < self.width);
        let from = within.or(self.signed.then_some(last));
        let bit = |mask: u128| from.map_or(0, |index| (mask >> index) & 1);
        Constant {
            width: 1,
            value: bit(self.value),
            unknown: bit(self.unknown),
            signed: false,
            span: self.span,
        }
    }
}

impl std::fmt::Display for Constant {
    /// The constant in hexadecimal, `1'h1`, or in binary with `x` for each
    /// bit an `x`, `z` or `?` digit states, `4'b10xx`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.unknown == 0 {
            return write!(f, "{}'h{:x}", self.width, self.value);
        }
        write!(f, "{}'b", self.width)?;
        for index in (0..self.width).rev() {
            let bit = if (self.unknown >> index) & 1 == 1 {
                'x'
            } else if (self.value >> index) & 1 == 1 {
                '1'
            } else {
                '0'
            };
            write!(f, "{bit}")?;
        }
        Ok(())
    }
}

/// A net named in a connection or an assignment: the whole net, one bit of a
/// bus or a part of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetRef<'a> {
    pub name: &'a str,
    pub name_span: Span,
    /// Which bits of the net: all of them, one, or a part of a bus.
    pub select: Select,
    /// From the name to the `]`, if any.
    pub span: Span,
}

/// The bits of a net that a [`NetRef`] names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Select {
    /// The net as declared: a scalar, or the whole of a bus.
    Whole,
    /// One bit of a bus, `[index]`.
    Bit(i64),
    /// A run of bits of a bus, `[msb:lsb]`, from the left index to the right.
    Part(Range),
}

/// Parses a Verilog file into its modules.
///
/// # Errors
///
/// Returns a [`ParseError`] carrying the span of the offending token when the
/// input is not in the subset read here: an unterminated comment or string, a
/// module without its `endmodule`, a missing `;` or a stray parenthesis, a
/// constant that states no bit or digit or has a digit outside its base, a
/// construct that is not read, a concatenation on the left of an assignment
/// that is not of nets, a port without a direction, or a duplicate module,
/// port, net or instance declaration. The input is never panicked on.
///
/// # Examples
///
/// ```
/// use chronos::netlist::{parse, Select, Value};
///
/// let src = "module top (a, b);\n  input a;\n  output b;\n  wire [1:0] n;\n  INV u1 ( .A(a), .ZN(n[0]) );\n  assign b = n[0];\nendmodule\n";
///
/// let design = parse(src)?;
/// let module = design.module("top").expect("the module");
/// assert_eq!(module.name, "top");
/// assert_eq!(module.ports[0].direction, chronos::liberty::Direction::Input);
/// assert_eq!(module.nets[0].range.map(|r| (r.msb, r.lsb)), Some((1, 0)));
/// let connection = &module.instances[0].connections[1];
/// assert_eq!(connection.pin, "ZN");
/// let Some(Value::Net(reference)) = &connection.value else {
///     panic!("ZN is tied to a net")
/// };
/// assert_eq!((reference.name, reference.select), ("n", Select::Bit(0)));
/// let [lhs] = module.assigns[0].lhs.as_slice() else {
///     panic!("b is assigned on its own")
/// };
/// assert_eq!(lhs.name, "b");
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
    /// A header declaration or a body declaration with an explicit `wire`.
    declares_net: bool,
}

/// A module while it is being read, with an index of every name so far, so
/// that a second declaration of a name is reported where it is written.
struct Builder<'a> {
    name: &'a str,
    name_span: Span,
    ports: Vec<PendingPort<'a>>,
    nets: Vec<Net<'a>>,
    instances: Vec<Instance<'a>>,
    assigns: Vec<Assign<'a>>,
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
            assigns: Vec::new(),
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
            declares_net: direction.is_some(),
        });
        Ok(())
    }

    /// The ports of an `input`, `output` or `inout` declaration of the body.
    fn declare_ports(
        &mut self,
        direction: Direction,
        keyword: &'static str,
        declares_net: bool,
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
            if let Some(&net) = self.net_index.get(name.text) {
                check_port_wire(name, declares_net, range, self.nets[net].range)?;
            }
            port.direction = Some(direction);
            port.declares_net = declares_net;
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
            if self.instance_index.contains_key(name.text) {
                return Err(name_collision(name.text, name.span));
            }
            if let Some(&port) = self.port_index.get(name.text) {
                let port = &self.ports[port];
                if port.direction.is_some() {
                    check_port_wire(name, port.declares_net, port.range, range)?;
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
        if self.port_index.contains_key(instance.name) || self.net_index.contains_key(instance.name)
        {
            return Err(name_collision(instance.name, instance.name_span));
        }
        self.instance_index
            .insert(instance.name, self.instances.len());
        self.instances.push(instance);
        Ok(())
    }

    /// The module, once every port has its direction.
    fn finish(self, span: Span) -> Result<Module<'a>, ParseError> {
        // A connection or an assignment may introduce an implicit net before or
        // after the instance with which it conflicts. All instance names are
        // known here.
        for reference in self.references() {
            if self.instance_index.contains_key(reference.name) {
                return Err(name_collision(reference.name, reference.name_span));
            }
        }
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
            assigns: self.assigns,
            span,
        })
    }

    /// Every net a connection or an assignment names, through concatenations.
    fn references(&self) -> impl Iterator<Item = &NetRef<'a>> + '_ {
        fn nets_of<'s, 'a>(value: &'s Value<'a>) -> Vec<&'s NetRef<'a>> {
            match value {
                Value::Net(reference) => vec![reference],
                Value::Const(_) => Vec::new(),
                Value::Concat(parts) => parts.iter().flat_map(|part| nets_of(part)).collect(),
            }
        }
        let connections = self
            .instances
            .iter()
            .flat_map(|instance| &instance.connections)
            .filter_map(|connection| connection.value.as_ref())
            .flat_map(nets_of);
        let assigned = self
            .assigns
            .iter()
            .flat_map(|assign| assign.lhs.iter().chain(nets_of(&assign.rhs)));
        connections.chain(assigned)
    }
}

fn name_collision(name: &str, span: Span) -> ParseError {
    ParseError::new(span, format!("'{name}' names both a net and an instance"))
}

fn check_port_wire(
    name: Token<'_>,
    port_declares_net: bool,
    port: Option<Range>,
    wire: Option<Range>,
) -> Result<(), ParseError> {
    if port_declares_net {
        return Err(ParseError::new(
            name.span,
            format!("net '{}' is declared twice", name.text),
        ));
    }
    let bounds = |range: Range| (range.msb, range.lsb);
    if port.map(bounds) != wire.map(bounds) {
        return Err(ParseError::new(
            name.span,
            format!("net '{}' does not match the range of its port", name.text),
        ));
    }
    Ok(())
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
    fn index(&mut self) -> Result<i64, ParseError> {
        let start = self.peek().span.start;
        let negative = self.peek().kind == TokenKind::Other('-');
        if negative || self.peek().kind == TokenKind::Other('+') {
            self.bump();
        }
        let token = self.require(TokenKind::Number, "a decimal bit index")?;
        let mut digits = String::new();
        if negative {
            digits.push('-');
        }
        for digit in token.text.chars().filter(|c| *c != '_') {
            if !digit.is_ascii_digit() {
                return Err(expected("a decimal bit index", token));
            }
            digits.push(digit);
        }
        digits.parse().map_err(|_| {
            ParseError::new(
                Span::new(start, token.span.end),
                format!("bit index {digits} is too large"),
            )
        })
    }

    /// Reads a net named in a connection or an assignment: a name with an
    /// optional bit select, `[index]`, or part select, `[msb:lsb]`.
    fn net_ref(&mut self, what: &str) -> Result<NetRef<'a>, ParseError> {
        let name = self.name(what)?;
        let mut select = Select::Whole;
        let mut end = name.span.end;
        if self.peek().kind == TokenKind::LBracket {
            let open = self.bump();
            let msb = self.index()?;
            if self.peek().kind == TokenKind::Colon {
                self.bump();
                let lsb = self.index()?;
                let close = self.require(TokenKind::RBracket, "']' after a bit range")?;
                select = Select::Part(Range {
                    msb,
                    lsb,
                    span: Span::new(open.span.start, close.span.end),
                });
                end = close.span.end;
            } else {
                let close = self.require(TokenKind::RBracket, "']' after a bit select")?;
                select = Select::Bit(msb);
                end = close.span.end;
            }
        }
        Ok(NetRef {
            name: name.text,
            name_span: name.span,
            select,
            span: Span::new(name.span.start, end),
        })
    }

    /// Reads a constant literal: a plain decimal number, or `size'value` with
    /// an optional `s` after the quote and a base of `b`, `o`, `d` or `h`.
    fn constant(&mut self) -> Result<Constant, ParseError> {
        let token = self.bump();
        let text = token.text;
        let error = |message: String| ParseError::new(token.span, message);
        let Some((size, rest)) = text.split_once('\'') else {
            let value = decimal(text)
                .ok_or_else(|| error(format!("constant {text} is too large")))?
                & (u128::MAX >> 96);
            return Ok(Constant {
                width: 32,
                value,
                unknown: 0,
                signed: true,
                span: token.span,
            });
        };
        let width = decimal(size)
            .filter(|&width| (1..=128).contains(&width))
            .ok_or_else(|| {
                error(format!(
                    "constant {text} states {size} bits; between 1 and 128 are read"
                ))
            })? as u32;
        let signed = rest.starts_with(['s', 'S']);
        let rest = rest.strip_prefix(['s', 'S']).unwrap_or(rest);
        let (radix, name): (u128, &str) = match rest.as_bytes().first() {
            Some(b'b' | b'B') => (2, "binary"),
            Some(b'o' | b'O') => (8, "octal"),
            Some(b'd' | b'D') => (10, "decimal"),
            Some(b'h' | b'H') => (16, "hexadecimal"),
            _ => return Err(error(format!("constant {text} states no base"))),
        };
        let mask = if width < 128 {
            u128::MAX >> (128 - width)
        } else {
            u128::MAX
        };
        let mut value: u128 = 0;
        let mut unknown: u128 = 0;
        let mut digits = 0;
        let mut leftmost_unknown = false;
        let mut any_unknown = false;
        for digit in rest[1..].chars().filter(|&digit| digit != '_') {
            digits += 1;
            let states_none = matches!(digit, 'x' | 'X' | 'z' | 'Z' | '?');
            any_unknown |= states_none;
            if digits == 1 {
                leftmost_unknown = states_none;
            }
            let (place, unknown_place) = match digit {
                'x' | 'X' | 'z' | 'Z' | '?' => (0, radix - 1),
                '0'..='9' | 'a'..='f' | 'A'..='F' => {
                    let place = u128::from(digit.to_digit(16).unwrap_or(0));
                    if place >= radix {
                        return Err(error(format!(
                            "the digit {digit:?} of constant {text} is not {name}"
                        )));
                    }
                    (place, 0)
                }
                _ => {
                    return Err(error(format!(
                        "the digit {digit:?} of constant {text} is not {name}"
                    )))
                }
            };
            // The digits beyond the size are cut off, as the language has it.
            value = value.wrapping_mul(radix).wrapping_add(place) & mask;
            unknown = unknown.wrapping_mul(radix).wrapping_add(unknown_place) & mask;
        }
        if digits == 0 {
            return Err(error(format!("constant {text} states no digit")));
        }
        if radix == 10 && any_unknown {
            // A decimal `x` or `z` stands alone and states every bit.
            if digits > 1 {
                return Err(error(format!(
                    "constant {text} mixes an unknown digit with others"
                )));
            }
            unknown = mask;
        } else if leftmost_unknown {
            // A leftmost `x` or `z` digit fills the bits the digits leave
            // unstated.
            let stated = digits * radix.trailing_zeros();
            if stated < width {
                unknown |= mask & (u128::MAX << stated);
            }
        }
        Ok(Constant {
            width,
            value,
            unknown,
            signed,
            span: token.span,
        })
    }

    /// Reads what a connection ties a pin to, or the right side of an
    /// assignment: a net, a constant, or a concatenation of them,
    /// `{ a, b[3:0], 2'b01 }`.
    fn value(&mut self) -> Result<Value<'a>, ParseError> {
        if self.peek().kind != TokenKind::Other('{') {
            return self.part();
        }
        self.bump();
        let mut parts = Vec::new();
        loop {
            parts.push(self.part()?);
            if self.peek().kind != TokenKind::Comma {
                break;
            }
            self.bump();
        }
        self.require(TokenKind::Other('}'), "'}' closing a concatenation")?;
        Ok(Value::Concat(parts))
    }

    /// Reads one part of a concatenation: a net or a constant, not another
    /// concatenation.
    fn part(&mut self) -> Result<Value<'a>, ParseError> {
        if self.peek().kind == TokenKind::Number {
            return Ok(Value::Const(self.constant()?));
        }
        Ok(Value::Net(self.net_ref("a net name or a constant")?))
    }

    /// Reads the left side of an assignment: a net, or a concatenation of
    /// nets, `{ hi, lo }`.
    fn lvalue(&mut self) -> Result<Vec<NetRef<'a>>, ParseError> {
        if self.peek().kind != TokenKind::Other('{') {
            return Ok(vec![self.net_ref("a net name")?]);
        }
        self.bump();
        let mut parts = Vec::new();
        loop {
            parts.push(self.net_ref("a net name")?);
            if self.peek().kind != TokenKind::Comma {
                break;
            }
            self.bump();
        }
        self.require(TokenKind::Other('}'), "'}' closing a concatenation")?;
        Ok(parts)
    }

    fn parse_design(&mut self) -> Result<Design<'a>, ParseError> {
        let mut modules = Vec::new();
        let mut module_names = HashSet::new();
        while !self.at_end() {
            if self.peek().kind == TokenKind::Timescale {
                self.bump();
                let (unit, _) = self.time_value()?;
                self.require(TokenKind::Other('/'), "'/' in a time scale")?;
                let (precision, span) = self.time_value()?;
                if precision > unit {
                    return Err(ParseError::new(
                        span,
                        "time-scale precision is coarser than the time unit",
                    ));
                }
            } else {
                modules.push(self.parse_module(&mut module_names)?);
            }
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

    /// Reads a time-scale argument as a power of ten in seconds and its span.
    fn time_value(&mut self) -> Result<(i8, Span), ParseError> {
        let magnitude = self.require(TokenKind::Number, "a time-scale magnitude")?;
        let magnitude_exponent = match magnitude.text {
            "1" => 0,
            "10" => 1,
            "100" => 2,
            _ => return Err(expected("1, 10 or 100", magnitude)),
        };
        let unit = self.require(TokenKind::Ident, "a time unit")?;
        let unit_exponent = match unit.text {
            "s" => 0,
            "ms" => -3,
            "us" => -6,
            "ns" => -9,
            "ps" => -12,
            "fs" => -15,
            _ => return Err(expected("a Verilog time unit", unit)),
        };
        Ok((
            magnitude_exponent + unit_exponent,
            Span::new(magnitude.span.start, unit.span.end),
        ))
    }

    fn parse_module(
        &mut self,
        module_names: &mut HashSet<&'a str>,
    ) -> Result<Module<'a>, ParseError> {
        let next = self.peek();
        if next.kind != TokenKind::Ident || next.text != "module" {
            return Err(expected("'module'", next));
        }
        let keyword = self.bump();
        let name = self.name("a module name")?;
        if !module_names.insert(name.text) {
            return Err(ParseError::new(
                name.span,
                format!("module '{}' is declared twice", name.text),
            ));
        }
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
            let mut range = None;
            let mut start = self.peek().span.start;
            loop {
                if let Some((found, _)) = self.direction() {
                    start = self.bump().span.start;
                    self.accept_keyword("wire");
                    direction = Some(found);
                    range = self.range()?;
                }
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
            let declares_net = self.accept_keyword("wire");
            let range = self.range()?;
            let names = self.names("a port name")?;
            let semi = self.require(TokenKind::Semi, "';' after the port declaration")?;
            return builder.declare_ports(
                direction,
                keyword,
                declares_net,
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
        if self.at_keyword("assign") {
            return self.parse_assign(builder);
        }
        let token = self.peek();
        if !is_name(token) {
            return Err(expected(
                "a port or net declaration, an instance, an assignment or 'endmodule'",
                token,
            ));
        }
        self.parse_instance(builder)
    }

    /// Reads a continuous assignment, or a comma-separated list of them:
    /// `assign nets = value;`, where the value is a net, or nets, of the same
    /// width, or a constant.
    fn parse_assign(&mut self, builder: &mut Builder<'a>) -> Result<(), ParseError> {
        let start = self.bump();
        let first = builder.assigns.len();
        loop {
            let lhs = self.lvalue()?;
            self.require(TokenKind::Other('='), "'=' in an assignment")?;
            let rhs = self.value()?;
            builder.assigns.push(Assign {
                lhs,
                rhs,
                span: Span::new(start.span.start, self.tokens[self.next - 1].span.end),
            });
            if self.peek().kind != TokenKind::Comma {
                break;
            }
            self.bump();
        }
        let semi = self.require(TokenKind::Semi, "';' after the assignment")?;
        for assign in &mut builder.assigns[first..] {
            assign.span.end = semi.span.end;
        }
        Ok(())
    }

    /// Reads an instance with named port connections, once its cell name is
    /// seen to be a name.
    fn parse_instance(&mut self, builder: &mut Builder<'a>) -> Result<(), ParseError> {
        let cell = self.bump();
        let first = builder.instances.len();
        loop {
            let name = self.name("an instance name")?;
            self.require(TokenKind::LParen, "'(' after the instance name")?;
            let connections = self.connections()?;
            let close = self.require(TokenKind::RParen, "')' after the connections")?;
            builder.add_instance(Instance {
                name: name.text,
                name_span: name.span,
                cell: cell.text,
                cell_span: cell.span,
                connections,
                span: Span::new(cell.span.start, close.span.end),
            })?;
            if self.peek().kind != TokenKind::Comma {
                break;
            }
            self.bump();
        }
        let semi = self.require(TokenKind::Semi, "';' after the instance")?;
        for instance in &mut builder.instances[first..] {
            instance.span.end = semi.span.end;
        }
        Ok(())
    }

    fn connections(&mut self) -> Result<Vec<Connection<'a>>, ParseError> {
        let mut connections = Vec::new();
        if self.peek().kind == TokenKind::RParen {
            return Ok(connections);
        }
        loop {
            let dot = self.require(TokenKind::Dot, "'.', starting a named port connection")?;
            let pin = self.name("a pin name")?;
            self.require(TokenKind::LParen, "'(' after the pin name")?;
            let value = if self.peek().kind == TokenKind::RParen {
                None
            } else {
                Some(self.value()?)
            };
            let close = self.require(TokenKind::RParen, "')' after the connection")?;
            connections.push(Connection {
                pin: pin.text,
                pin_span: pin.span,
                value,
                span: Span::new(dot.span.start, close.span.end),
            });
            if self.peek().kind == TokenKind::RParen {
                return Ok(connections);
            }
            self.require(TokenKind::Comma, "',' between named port connections")?;
        }
    }
}

/// Whether `text` is a reserved word, which cannot name anything.
fn is_keyword(text: &str) -> bool {
    KEYWORDS.binary_search(&text).is_ok()
}

/// The value of the decimal digits of `text`, where `_` separates digits;
/// `None` for any other character, or a value above `u128`.
fn decimal(text: &str) -> Option<u128> {
    text.chars()
        .filter(|&digit| digit != '_')
        .try_fold(0u128, |value, digit| {
            digit
                .to_digit(10)
                .and_then(|digit| value.checked_mul(10)?.checked_add(u128::from(digit)))
        })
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
        TokenKind::Timescale => quoted(token.text),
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
