//! Link step: a [`Module`] resolved against a [`Library`].
//!
//! [`link`] gives every instance its library cell and every named connection
//! its library pin, with the pin's direction. From those it finds, for every
//! net bit, the terminal that drives it and the terminals that load it. A net
//! bit is a scalar net or one bit of a bus. Every bit of every port is one,
//! connected or not, a bus port from the left index of its range to the right
//! one; a bit of a bus of `wire`s is one once a connection or an assignment
//! names it; and a name that no declaration covers is an implicit scalar net,
//! as the language's default net type has it. A port, or one side of an
//! assignment, of more than 65536 bits is a [`LinkError::TooWide`], since each
//! of its bits becomes a net bit.
//!
//! A driver is an `output` pin of an instance or an `input` port of the
//! module; a load is an `input` pin or an `output` port; an `inout` pin or
//! port is both. A net bit with two drivers is an error rather than a choice.
//!
//! A connection to a constant, `.D(1'h1)`, ties the pin to no net bit: it
//! drives and loads nothing, and the pin is [`InstancePin::constant`] and no
//! [`InstancePin::net`]; a concatenation on a pin is a
//! [`LinkError::Concatenation`], since a pin takes one bit, and a constant on
//! an `output` or `inout` pin is a [`LinkError::ConstantOutput`]. A constant on the
//! right of an assignment, `assign y = 1'h0;`, stands for the driver of the
//! bits on the left ([`BitNet::constant`]), so nothing drives them either; a
//! constant and a driver on one wire is a [`LinkError::MultipleDrivers`], as
//! two constants of different values are. An `x` or `z` digit changes
//! nothing: timing reads no value of a constant.
//!
//! A continuous assignment, `assign lhs = rhs;`, joins the bits of its two
//! sides one by one, each from the left index it writes to the right, through
//! bit selects, part selects, whole buses and concatenations, so the sides
//! must be of equal width ([`LinkError::WidthMismatch`]); a part select runs
//! the way its bus does ([`LinkError::ReversedPartSelect`]). A constant alone on
//! the right is truncated or extended to the width of the left and ties it bit
//! by bit; a constant
//! among the parts of a concatenation counts its bits, and ties the bits
//! opposite it one by one. The joined bits are one wire under several names:
//! each keeps its name and its port, [`Netlist::aliases`] lists them together,
//! and the driver of one is the driver of all, so the graph carries it to the
//! loads of every name. The loads stay with the name they are tied to. Two
//! drivers joined are a [`LinkError::MultipleDrivers`]; a cycle of assignments
//! joins bits that already are one wire and is no error.
//!
//! Nothing here panics on input. What cannot be resolved is a [`LinkError`]
//! with the span of the name at fault.

use std::collections::HashMap;
use std::fmt;

use super::{Assign, Constant, Instance, Module, NetRef, Range, Select, Value};
use crate::liberty::{Cell, Direction, Pin, Pos};
use crate::liberty::{Library, Span};

/// The most bits a port, or one side of an assignment, may have: each becomes
/// a net bit.
const MAX_BUS_BITS: u128 = 1 << 16;

/// Links `module` against `library`.
///
/// # Errors
///
/// Returns a [`LinkError`] naming the cell, pin or net at fault when an
/// instance names a cell the library does not have, a connection names a pin
/// its cell does not have or names one twice, a pin is internal to its cell,
/// a connection selects a bit no declaration provides, or names a whole
/// bus, a part of one or a concatenation where one bit is needed, a pin that
/// drives is tied to a constant, a part select runs against its bus, an
/// assignment joins sides of different widths, a net bit has two drivers, or
/// a port or an assignment is too wide.
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse, Terminal};
///
/// let library_src = r#"
///   library (demo) {
///     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     cell (INV) { pin (A) { direction : input; } pin (ZN) { direction : output; } }
///   }
/// "#;
/// let library = Library::from_ast(&parse_library(library_src)?)?;
/// let netlist_src = "module top (a, b);\n  input a;\n  output b;\n  wire n;\n  INV u1 (.A(a), .ZN(n));\n  INV u2 (.A(n), .ZN(b));\nendmodule\n";
/// let design = parse(netlist_src)?;
/// let netlist = link(&design.modules[0], &library)?;
///
/// let n = netlist.net("n").expect("the net");
/// assert!(matches!(n.driver, Some(Terminal::Pin { instance: 0, pin: 1 })));
/// assert_eq!(netlist.name(n.driver.expect("a driver")), "u1.ZN");
/// assert_eq!(n.loads.len(), 1);
/// assert_eq!(netlist.instance("u2").expect("the instance").cell.name, "INV");
/// let names: Vec<&str> = netlist.nets.iter().map(|net| net.name.as_str()).collect();
/// assert_eq!(names, ["a", "b", "n"]);
///
/// let two = "module top (a, b, c);\n  input a, b;\n  output c;\n  INV u1 (.A(a), .ZN(c));\n  INV u2 (.A(b), .ZN(c));\nendmodule\n";
/// assert!(link(&parse(two)?.modules[0], &library).is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn link<'lib>(module: &Module<'_>, library: &'lib Library) -> Result<Netlist<'lib>, LinkError> {
    Linker::new(module, library).run()
}

/// A module linked against a library: its instances resolved to cells and its
/// net bits with their drivers and loads.
#[derive(Debug, Clone, PartialEq)]
pub struct Netlist<'lib> {
    /// The name of the module.
    pub module: String,
    /// The instances of the module, in source order, each with its cell.
    pub instances: Vec<CellInstance<'lib>>,
    /// The net bits: first the port bits in port order, a bus port from the
    /// left index of its range to the right one, then the scalar nets in
    /// declaration order, then every other bit in the order a connection or
    /// an assignment first names it.
    pub nets: Vec<BitNet>,
    /// The wires: each the net bits the assignments join, by rising index.
    wires: Vec<Vec<NetId>>,
    /// The index in `wires` of the wire of each net bit.
    wire_of: Vec<usize>,
}

impl<'lib> Netlist<'lib> {
    /// The same nets with `instances` in place of these, which must be the
    /// same instances and connections bound to other cells.
    pub(crate) fn with_instances<'a>(&self, instances: Vec<CellInstance<'a>>) -> Netlist<'a> {
        Netlist {
            module: self.module.clone(),
            instances,
            nets: self.nets.clone(),
            wires: self.wires.clone(),
            wire_of: self.wire_of.clone(),
        }
    }

    /// Looks up the Verilog spelling in [`BitNet::name`], including the final
    /// space for an escaped scalar identifier.
    pub fn net(&self, name: &str) -> Option<&BitNet> {
        self.nets.iter().find(|net| net.name == name)
    }

    /// The instance called `name`.
    pub fn instance(&self, name: &str) -> Option<&CellInstance<'lib>> {
        self.instances.iter().find(|instance| instance.name == name)
    }

    /// The net bits that continuous assignments join with `net`, itself
    /// among them, by rising index: the one bit alone where no assignment
    /// names it. They are one wire, and [`BitNet::driver`] is the same on
    /// each.
    pub fn aliases(&self, net: NetId) -> &[NetId] {
        &self.wires[self.wire_of[net.0]]
    }

    /// The first net bit of a wire, used as its identity.
    pub(crate) fn wire_head(&self, net: NetId) -> Option<NetId> {
        self.wire_of.get(net.0).map(|&wire| self.wires[wire][0])
    }

    /// All the wires, with the names of each wire in netlist order.
    pub(crate) fn wires(&self) -> impl Iterator<Item = &[NetId]> {
        self.wires.iter().map(Vec::as_slice)
    }

    /// Every terminal loading the wire, with the net bit it is tied to.
    pub(crate) fn wire_loads(
        &self,
        net: NetId,
    ) -> impl Iterator<Item = (NetId, Terminal)> + Clone + '_ {
        self.aliases(net).iter().flat_map(|&alias| {
            self.nets[alias.0]
                .loads
                .iter()
                .map(move |&load| (alias, load))
        })
    }

    /// How a terminal is named in a diagnostic: the port for a port bit,
    /// `instance.pin` for an instance pin.
    pub fn name(&self, terminal: Terminal) -> String {
        name_of(&self.nets, &self.instances, terminal)
    }

    /// How a terminal is named in a timing report: the port for a port bit,
    /// `instance/pin` for an instance pin. A diagnostic writes
    /// [`Netlist::name`], with a dot.
    pub fn report_name(&self, terminal: Terminal) -> String {
        match terminal {
            Terminal::Port(net) => self.nets[net.0].name.clone(),
            Terminal::Pin { instance, pin } => {
                let instance = &self.instances[instance];
                format!("{}/{}", instance.name, instance.pins[pin].pin.name)
            }
        }
    }
}

/// An instance of the module resolved to a cell of the library.
#[derive(Debug, Clone, PartialEq)]
pub struct CellInstance<'lib> {
    /// The instance name.
    pub name: String,
    pub name_span: Span,
    /// The library cell the instance names.
    pub cell: &'lib Cell,
    /// The named connections, in source order, each with its library pin.
    pub pins: Vec<InstancePin<'lib>>,
    /// The entire instantiation statement, shared by instances declared together.
    pub span: Span,
}

/// A named connection resolved to a library pin and, unless it was left open,
/// to a net bit or a constant.
#[derive(Debug, Clone, PartialEq)]
pub struct InstancePin<'lib> {
    /// The library pin the connection names.
    pub pin: &'lib Pin,
    /// The net bit it is tied to, or `None` for a connection left open or
    /// tied to a constant.
    pub net: Option<NetId>,
    /// The constant it is tied to, if it is; `net` is then `None`. The pin
    /// drives and loads no net bit, and no arrival starts at it.
    pub constant: Option<Constant>,
    /// From `.` to the closing `)`.
    pub span: Span,
}

/// One bit of a net, with what drives and loads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitNet {
    /// The Verilog spelling of this bit. For example, `a[0]` selects a bus bit,
    /// while the string `"\\a[0] "` names an escaped scalar. A space terminates
    /// an escaped identifier before any bit select.
    pub name: String,
    /// Where the net is declared, or where an implicit net is first named.
    pub span: Span,
    /// Whether a declaration covers the net. A name that only a connection
    /// covers is an implicit scalar net, as the language's default has it.
    pub implicit: bool,
    /// The direction of the port the net is tied to, if it is one.
    pub port: Option<Direction>,
    /// The constant an assignment ties to the net bit, if any; `driver` is
    /// then `None`, and no arrival starts at the bit.
    pub constant: Option<Constant>,
    /// The output pin or input port that drives the net, if any. Where
    /// assignments join bits, the same terminal drives each of them.
    pub driver: Option<Terminal>,
    /// The input pins and output ports tied to the net by that name, in
    /// source order.
    pub loads: Vec<Terminal>,
}

/// A net bit of a [`Netlist`]: its index in `nets`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NetId(pub usize);

/// What is tied to a net bit: a port of the module or a pin of an instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Terminal {
    /// A port bit, which is tied to the net bit `NetId`.
    Port(NetId),
    /// The connection `pin` of the instance `instance`, both indices into the
    /// `instances` of the [`Netlist`] and its `pins`.
    Pin { instance: usize, pin: usize },
}

/// Why a module could not be linked against a library, and where.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkError {
    /// An instance of a cell the library does not have.
    UnknownCell {
        /// The cell name as written.
        cell: String,
        /// The cell name.
        span: Span,
    },
    /// A connection to a pin its cell does not have.
    UnknownPin {
        /// The instance whose connection it is.
        instance: String,
        /// The name of the cell.
        cell: String,
        /// The pin name as written.
        pin: String,
        /// The pin name.
        span: Span,
    },
    /// Two connections to one pin of an instance.
    DuplicatePin {
        /// The instance.
        instance: String,
        /// The pin name.
        pin: String,
        /// The second pin name.
        span: Span,
    },
    /// A connection to a pin that is internal to its cell.
    InternalPin {
        /// The instance.
        instance: String,
        /// The name of the cell.
        cell: String,
        /// The pin name.
        pin: String,
        /// The pin name.
        span: Span,
    },
    /// A net bit with a second driver: a second output pin or input port
    /// tied to it, or an assignment that joins two driven wires.
    MultipleDrivers {
        /// The net bit.
        net: String,
        /// The terminal at `span`, or the constant there.
        driver: String,
        /// The terminal that drove the net bit already, or its constant.
        existing: String,
        /// The second driver's connection or assignment.
        span: Span,
    },
    /// A bus named whole where one bit is needed.
    WholeBus {
        /// The bus name as written.
        net: String,
        /// The name in the connection.
        span: Span,
    },
    /// A part of a bus named where one bit is needed.
    PartSelect {
        /// The bus name as written.
        net: String,
        /// The part select in the connection.
        span: Span,
    },
    /// A part select whose indices run against the range of its bus.
    ReversedPartSelect {
        /// The reference as written.
        net: String,
        /// The part select.
        span: Span,
    },
    /// An `output` or `inout` pin connected to a constant.
    ConstantOutput {
        /// The instance.
        instance: String,
        /// The pin name.
        pin: String,
        /// The connection.
        span: Span,
    },
    /// A concatenation connected to one pin.
    Concatenation {
        /// The connection.
        span: Span,
    },
    /// A bit selected from a scalar net.
    NotABus {
        /// The net name as written.
        net: String,
        /// The bit selected.
        index: i64,
        /// The reference with the select.
        span: Span,
    },
    /// A bit selected outside the range of its bus.
    BitOutOfRange {
        /// The bus name as written.
        net: String,
        /// The bit selected.
        index: i64,
        /// The range of the bus, `[msb, lsb]`.
        msb: i64,
        lsb: i64,
        /// The reference with the select.
        span: Span,
    },
    /// A bit selected from a name no declaration covers.
    UndeclaredBus {
        /// The name as written.
        name: String,
        /// The bit selected.
        index: i64,
        /// The reference with the select.
        span: Span,
    },
    /// An assignment whose sides have different widths.
    WidthMismatch {
        /// The net on the left, with its select.
        lhs: String,
        /// The net on the right, with its select.
        rhs: String,
        /// The bits on the left.
        lhs_width: usize,
        /// The bits on the right.
        rhs_width: usize,
        /// The assignment.
        span: Span,
    },
    /// A port, or one side of an assignment, with more bits than the link
    /// makes net bits of.
    TooWide {
        /// The net as written, with its select.
        net: String,
        /// The bits it has.
        bits: u128,
        /// The range, or the reference.
        span: Span,
    },
}

impl LinkError {
    /// Where in the file the error is.
    pub fn span(&self) -> Span {
        match self {
            Self::UnknownCell { span, .. }
            | Self::UnknownPin { span, .. }
            | Self::DuplicatePin { span, .. }
            | Self::InternalPin { span, .. }
            | Self::MultipleDrivers { span, .. }
            | Self::WholeBus { span, .. }
            | Self::PartSelect { span, .. }
            | Self::Concatenation { span }
            | Self::ReversedPartSelect { span, .. }
            | Self::ConstantOutput { span, .. }
            | Self::NotABus { span, .. }
            | Self::BitOutOfRange { span, .. }
            | Self::UndeclaredBus { span, .. }
            | Self::WidthMismatch { span, .. }
            | Self::TooWide { span, .. } => *span,
        }
    }
}

impl fmt::Display for LinkError {
    /// `line:column: message`, in the manner of a compiler diagnostic.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: ", self.span().start)?;
        match self {
            Self::UnknownCell { cell, .. } => write!(f, "no cell {cell:?} in the library"),
            Self::UnknownPin {
                instance, cell, pin, ..
            } => write!(
                f,
                "instance {instance:?}: cell {cell:?} has no pin {pin:?}"
            ),
            Self::DuplicatePin { instance, pin, .. } => {
                write!(
                    f,
                    "pin {pin:?} of instance {instance:?} is connected twice"
                )
            }
            Self::InternalPin {
                instance, cell, pin, ..
            } => write!(
                f,
                "pin {pin:?} of instance {instance:?} is internal to cell {cell:?} and cannot be connected"
            ),
            Self::MultipleDrivers {
                net,
                driver,
                existing,
                ..
            } => write!(
                f,
                "net {net:?} has a second driver {driver}; it is already driven by {existing}"
            ),
            Self::WholeBus { net, .. } => {
                write!(f, "bus {net:?} is connected whole; select one bit")
            }
            Self::PartSelect { net, .. } => {
                write!(f, "a part of bus {net:?} is connected; select one bit")
            }
            Self::ReversedPartSelect { net, .. } => write!(
                f,
                "the part select {net:?} runs against the range of its bus"
            ),
            Self::ConstantOutput { instance, pin, .. } => write!(
                f,
                "pin {pin:?} of instance {instance:?} drives, so it cannot be tied to a constant"
            ),
            Self::Concatenation { .. } => {
                write!(f, "a concatenation is connected; tie the pin to one bit")
            }
            Self::NotABus { net, index, .. } => {
                write!(f, "{net:?} is not a bus and has no bit {index}")
            }
            Self::BitOutOfRange {
                net,
                index,
                msb,
                lsb,
                ..
            } => write!(f, "bit {index} of {net:?} is outside its range [{msb}, {lsb}]"),
            Self::UndeclaredBus { name, index, .. } => write!(
                f,
                "no bus {name:?} is declared, so it has no bit {index}"
            ),
            Self::WidthMismatch {
                lhs,
                rhs,
                lhs_width,
                rhs_width,
                ..
            } => write!(
                f,
                "an assignment joins bits one by one: {rhs:?} has {} but {lhs:?} has {}",
                bits(*rhs_width),
                bits(*lhs_width)
            ),
            Self::TooWide { net, bits, .. } => write!(
                f,
                "{net:?} has {bits} bits; at most {MAX_BUS_BITS} are read"
            ),
        }
    }
}

impl std::error::Error for LinkError {}

/// `count` as a number of bits reads in a diagnostic.
fn bits(count: usize) -> String {
    format!("{count} bit{}", if count == 1 { "" } else { "s" })
}

/// What a declaration says about a name: its range, and the direction of the
/// port it names, if it names one.
#[derive(Debug, Clone, Copy)]
struct Declared {
    range: Option<Range>,
    port: Option<Direction>,
    span: Span,
}

/// What drives a group of joined bits while they are linked.
#[derive(Debug, Clone, Copy)]
enum Driver {
    Terminal(Terminal),
    Constant(Constant),
}

/// One bit of the right side of an assignment: a net bit, or one bit of a
/// constant.
#[derive(Debug, Clone, Copy)]
enum Bit {
    Net(NetId),
    Const(Constant),
}

/// An item of the module body that the linker reads, with where it starts.
enum Item<'a> {
    Instance(&'a Instance<'a>),
    Assign(&'a Assign<'a>),
}

struct Linker<'a, 'lib> {
    library: &'lib Library,
    module: &'a Module<'a>,
    declared: HashMap<&'a str, Declared>,
    bits: HashMap<(&'a str, Option<i64>), NetId>,
    instances: Vec<CellInstance<'lib>>,
    nets: Vec<BitNet>,
    /// The bit that heads the group of each net bit among the bits the
    /// assignments join: the bit itself until one does, then the lowest bit
    /// of its group.
    parent: Vec<NetId>,
}

impl<'a, 'lib> Linker<'a, 'lib> {
    fn new(module: &'a Module<'a>, library: &'lib Library) -> Self {
        let mut declared: HashMap<&'a str, Declared> =
            HashMap::with_capacity(module.ports.len() + module.nets.len());
        for net in &module.nets {
            declared.insert(
                net.name,
                Declared {
                    range: net.range,
                    port: None,
                    span: net.name_span,
                },
            );
        }
        for port in &module.ports {
            let entry = declared.entry(port.name).or_insert(Declared {
                range: port.range,
                port: None,
                span: port.name_span,
            });
            entry.port = Some(port.direction);
        }
        Linker {
            library,
            module,
            declared,
            bits: HashMap::new(),
            instances: Vec::with_capacity(module.instances.len()),
            nets: Vec::new(),
            parent: Vec::new(),
        }
    }

    fn run(mut self) -> Result<Netlist<'lib>, LinkError> {
        for port in &self.module.ports {
            self.declared_bits(port.name, port.range, port.name_span)?;
        }
        for net in &self.module.nets {
            if net.range.is_none() {
                self.bit(net.name, None, net.name_span)?;
            }
        }
        for item in self.items() {
            match item {
                Item::Instance(instance) => self.link_instance(instance)?,
                Item::Assign(assign) => self.link_assign(assign)?,
            }
        }
        Ok(self.finish())
    }

    /// The net bit of a scalar port, or of every bit of a bus port, in the
    /// order its range writes them.
    fn declared_bits(
        &mut self,
        name: &'a str,
        range: Option<Range>,
        span: Span,
    ) -> Result<(), LinkError> {
        let Some(range) = range else {
            self.bit(name, None, span)?;
            return Ok(());
        };
        self.check_width(name, range.width(), range.span)?;
        for index in indices(range) {
            self.bit(name, Some(index), span)?;
        }
        Ok(())
    }

    /// The instances and the assignments in source order, so that an error
    /// is reported at the first construct at fault.
    fn items(&self) -> Vec<Item<'a>> {
        let mut items: Vec<Item<'a>> = self
            .module
            .instances
            .iter()
            .map(Item::Instance)
            .chain(self.module.assigns.iter().map(Item::Assign))
            .collect();
        items.sort_by_key(|item| match item {
            Item::Instance(instance) => instance.span.start.offset,
            Item::Assign(assign) => assign.span.start.offset,
        });
        items
    }

    fn link_instance(&mut self, instance: &Instance<'a>) -> Result<(), LinkError> {
        let cell = self
            .library
            .cell(instance.cell)
            .ok_or_else(|| LinkError::UnknownCell {
                cell: instance.cell.to_owned(),
                span: instance.cell_span,
            })?;
        let index = self.instances.len();
        self.instances.push(CellInstance {
            name: instance.name.to_owned(),
            name_span: instance.name_span,
            cell,
            pins: Vec::with_capacity(instance.connections.len()),
            span: instance.span,
        });
        for connection in &instance.connections {
            let pin = cell
                .pin(connection.pin)
                .ok_or_else(|| LinkError::UnknownPin {
                    instance: instance.name.to_owned(),
                    cell: cell.name.clone(),
                    pin: connection.pin.to_owned(),
                    span: connection.pin_span,
                })?;
            let duplicate = self.instances[index]
                .pins
                .iter()
                .any(|other| other.pin.name == pin.name);
            if duplicate {
                return Err(LinkError::DuplicatePin {
                    instance: instance.name.to_owned(),
                    pin: connection.pin.to_owned(),
                    span: connection.pin_span,
                });
            }
            if pin.direction == Direction::Internal {
                return Err(LinkError::InternalPin {
                    instance: instance.name.to_owned(),
                    cell: cell.name.clone(),
                    pin: connection.pin.to_owned(),
                    span: connection.pin_span,
                });
            }
            if drives(pin.direction) && matches!(connection.value, Some(Value::Const(_))) {
                return Err(LinkError::ConstantOutput {
                    instance: instance.name.to_owned(),
                    pin: connection.pin.to_owned(),
                    span: connection.span,
                });
            }
            let (net, constant) = match &connection.value {
                None => (None, None),
                Some(Value::Const(constant)) => (None, Some(*constant)),
                Some(Value::Net(reference)) => (Some(self.pin_net(reference)?), None),
                Some(Value::Concat(_)) => {
                    return Err(LinkError::Concatenation {
                        span: connection.span,
                    })
                }
            };
            let pins = &mut self.instances[index].pins;
            let connected = pins.len();
            pins.push(InstancePin {
                pin,
                net,
                constant,
                span: connection.span,
            });
            if let Some(net) = net {
                self.connect(net, index, connected, pin.direction, connection.span)?;
            }
        }
        Ok(())
    }

    /// The one net bit a connection names: the whole of a scalar, or one bit
    /// of a bus.
    fn pin_net(&mut self, reference: &NetRef<'a>) -> Result<NetId, LinkError> {
        match reference.select {
            Select::Whole => self.bit(reference.name, None, reference.span),
            Select::Bit(index) => self.bit(reference.name, Some(index), reference.span),
            Select::Part(_) => Err(LinkError::PartSelect {
                net: reference.name.to_owned(),
                span: reference.span,
            }),
        }
    }

    /// Records that pin `pin` of instance `instance`, of `direction`, is tied
    /// to the net bit `net`.
    fn connect(
        &mut self,
        net: NetId,
        instance: usize,
        pin: usize,
        direction: Direction,
        span: Span,
    ) -> Result<(), LinkError> {
        let terminal = Terminal::Pin { instance, pin };
        if drives(direction) {
            let head = self.find(net);
            if let Some(existing) = self.driver_of(head) {
                return Err(LinkError::MultipleDrivers {
                    net: self.nets[net.0].name.clone(),
                    driver: name_of(&self.nets, &self.instances, terminal),
                    existing: self.describe(existing),
                    span,
                });
            }
            self.nets[head.0].driver = Some(terminal);
        }
        if loads(direction) {
            self.nets[net.0].loads.push(terminal);
        }
        Ok(())
    }

    /// Joins the bits of an assignment one by one, or ties them to its
    /// constant.
    fn link_assign(&mut self, assign: &Assign<'a>) -> Result<(), LinkError> {
        let lhs_width = self.lvalue_width(&assign.lhs);
        for reference in &assign.lhs {
            self.check_width(reference.name, self.width(reference), reference.span)?;
        }
        self.check_width(&spelled_lvalue(&assign.lhs), lhs_width, assign.span)?;
        // A constant on its own on the right is sized to the left side, as
        // the language has it; inside a concatenation it counts its bits.
        if let Value::Const(constant) = &assign.rhs {
            let lhs = self.expanded_lvalue(&assign.lhs)?;
            for (index, bit) in lhs.into_iter().rev().enumerate() {
                self.tie(bit, constant.extended_bit(index), assign.span)?;
            }
            return Ok(());
        }
        let rhs_width = self.value_width(&assign.rhs);
        let (rhs, rhs_span) = placed(&assign.rhs);
        self.check_width(&rhs, rhs_width, rhs_span)?;
        if rhs_width != lhs_width {
            return Err(LinkError::WidthMismatch {
                lhs: spelled_lvalue(&assign.lhs),
                rhs: spelled_value(&assign.rhs),
                lhs_width: lhs_width as usize,
                rhs_width: rhs_width as usize,
                span: assign.span,
            });
        }
        let lhs = self.expanded_lvalue(&assign.lhs)?;
        let rhs = self.expanded_value(&assign.rhs)?;
        for (lhs, rhs) in lhs.iter().zip(&rhs) {
            match rhs {
                Bit::Net(rhs) => self.join(*lhs, *rhs, assign.span)?,
                Bit::Const(constant) => self.tie(*lhs, *constant, assign.span)?,
            }
        }
        Ok(())
    }

    /// The net bits the left side of an assignment names, in the order it
    /// writes them, made on first use.
    fn expanded_lvalue(&mut self, lhs: &[NetRef<'a>]) -> Result<Vec<NetId>, LinkError> {
        let mut bits = Vec::new();
        for reference in lhs {
            bits.extend(self.expanded(reference)?);
        }
        Ok(bits)
    }

    /// The bits the right side of an assignment names, in the order it
    /// writes them: a net bit, or one bit of a constant.
    fn expanded_value(&mut self, value: &Value<'a>) -> Result<Vec<Bit>, LinkError> {
        Ok(match value {
            Value::Net(reference) => self
                .expanded(reference)?
                .into_iter()
                .map(Bit::Net)
                .collect(),
            Value::Const(constant) => (0..constant.width)
                .filter_map(|index| constant.bit(index))
                .rev()
                .map(Bit::Const)
                .collect(),
            Value::Concat(parts) => {
                let mut bits = Vec::new();
                for part in parts {
                    bits.extend(self.expanded_value(part)?);
                }
                bits
            }
        })
    }

    /// The number of bits the left side of an assignment names, before any
    /// of them is made.
    fn lvalue_width(&self, lhs: &[NetRef<'a>]) -> u128 {
        lhs.iter().map(|reference| self.width(reference)).sum()
    }

    /// The number of bits a value names, before any of them is made.
    fn value_width(&self, value: &Value<'a>) -> u128 {
        match value {
            Value::Net(reference) => self.width(reference),
            Value::Const(constant) => u128::from(constant.width),
            Value::Concat(parts) => parts.iter().map(|part| self.value_width(part)).sum(),
        }
    }

    /// The number of bits a reference names, before any of them is made.
    fn width(&self, reference: &NetRef<'a>) -> u128 {
        match reference.select {
            Select::Whole => self
                .declared
                .get(reference.name)
                .and_then(|declared| declared.range)
                .map_or(1, Range::width),
            Select::Bit(_) => 1,
            Select::Part(range) => range.width(),
        }
    }

    /// Refuses a bus of more bits than the link makes net bits of.
    fn check_width(&self, name: &str, bits: u128, span: Span) -> Result<(), LinkError> {
        if bits > MAX_BUS_BITS {
            return Err(LinkError::TooWide {
                net: name.to_owned(),
                bits,
                span,
            });
        }
        Ok(())
    }

    /// The net bits a reference names, in the order it writes them, made on
    /// first use.
    fn expanded(&mut self, reference: &NetRef<'a>) -> Result<Vec<NetId>, LinkError> {
        let range = match reference.select {
            Select::Whole => self
                .declared
                .get(reference.name)
                .and_then(|declared| declared.range),
            Select::Bit(index) => {
                return Ok(vec![self.bit(
                    reference.name,
                    Some(index),
                    reference.span,
                )?])
            }
            Select::Part(range) => {
                let declared = self
                    .declared
                    .get(reference.name)
                    .and_then(|declared| declared.range);
                let reversed = declared.is_some_and(|declared| {
                    range.msb != range.lsb
                        && declared.msb != declared.lsb
                        && (range.msb > range.lsb) != (declared.msb > declared.lsb)
                });
                if reversed {
                    return Err(LinkError::ReversedPartSelect {
                        net: spelled(reference),
                        span: reference.span,
                    });
                }
                Some(range)
            }
        };
        let Some(range) = range else {
            return Ok(vec![self.bit(reference.name, None, reference.span)?]);
        };
        indices(range)
            .map(|index| self.bit(reference.name, Some(index), reference.span))
            .collect()
    }

    /// Joins the wire of `lhs`, the bit an assignment drives, with the wire
    /// of `rhs`, the bit it is driven by; `span` is the assignment.
    fn join(&mut self, lhs: NetId, rhs: NetId, span: Span) -> Result<(), LinkError> {
        let (mut left, mut right) = (self.find(lhs), self.find(rhs));
        if left == right {
            return Ok(());
        }
        if let (Some(existing), Some(driver)) = (self.driver_of(left), self.driver_of(right)) {
            let same_constant = matches!((existing, driver), (Driver::Constant(a), Driver::Constant(b)) if a.same_value(&b));
            if !same_constant {
                return Err(LinkError::MultipleDrivers {
                    net: self.nets[lhs.0].name.clone(),
                    driver: self.describe(driver),
                    existing: self.describe(existing),
                    span,
                });
            }
        }
        if left > right {
            std::mem::swap(&mut left, &mut right);
        }
        let taken = self.driver_of(right);
        self.parent[right.0] = left;
        if self.driver_of(left).is_none() {
            match taken {
                Some(Driver::Terminal(terminal)) => self.nets[left.0].driver = Some(terminal),
                Some(Driver::Constant(constant)) => self.nets[left.0].constant = Some(constant),
                None => {}
            }
        }
        Ok(())
    }

    /// Ties the net bit `net` to the constant of an assignment.
    fn tie(&mut self, net: NetId, constant: Constant, span: Span) -> Result<(), LinkError> {
        let head = self.find(net);
        match self.driver_of(head) {
            Some(Driver::Constant(existing)) if existing.same_value(&constant) => Ok(()),
            Some(existing) => Err(LinkError::MultipleDrivers {
                net: self.nets[net.0].name.clone(),
                driver: constant.to_string(),
                existing: self.describe(existing),
                span,
            }),
            None => {
                self.nets[head.0].constant = Some(constant);
                Ok(())
            }
        }
    }

    /// What drives the group of bits that `head` heads, while linking: only
    /// the head of a group records it.
    fn driver_of(&self, head: NetId) -> Option<Driver> {
        self.nets[head.0]
            .driver
            .map(Driver::Terminal)
            .or(self.nets[head.0].constant.map(Driver::Constant))
    }

    /// How a driver is named in a diagnostic.
    fn describe(&self, driver: Driver) -> String {
        match driver {
            Driver::Terminal(terminal) => name_of(&self.nets, &self.instances, terminal),
            Driver::Constant(constant) => constant.to_string(),
        }
    }

    /// The bit that heads the group of `net`.
    fn find(&mut self, mut net: NetId) -> NetId {
        while self.parent[net.0] != net {
            let up = self.parent[net.0];
            self.parent[net.0] = self.parent[up.0];
            net = self.parent[net.0];
        }
        net
    }

    /// Gives every bit of a joined group the driver of its head, and keeps
    /// the group of each.
    fn finish(mut self) -> Netlist<'lib> {
        let count = self.nets.len();
        let mut wires: Vec<Vec<NetId>> = Vec::new();
        let mut wire_of = Vec::with_capacity(count);
        for index in 0..count {
            let net = NetId(index);
            let head = self.find(net);
            // The head of a group is its lowest bit, so it is met first.
            if head == net {
                wire_of.push(wires.len());
                wires.push(vec![net]);
            } else {
                let wire = wire_of[head.0];
                wire_of.push(wire);
                wires[wire].push(net);
                self.nets[index].driver = self.nets[head.0].driver;
                self.nets[index].constant = self.nets[head.0].constant;
            }
        }
        Netlist {
            module: self.module.name.to_owned(),
            instances: self.instances,
            nets: self.nets,
            wires,
            wire_of,
        }
    }

    /// The net bit that `name`, with the optional `index` of a bit select,
    /// stands for; it is created on first use.
    fn bit(&mut self, name: &'a str, index: Option<i64>, span: Span) -> Result<NetId, LinkError> {
        if let Some(&id) = self.bits.get(&(name, index)) {
            return Ok(id);
        }
        let declared = self.declared.get(name).copied();
        if declared.is_none() && index.is_some() {
            return Err(LinkError::UndeclaredBus {
                name: name.to_owned(),
                index: index.unwrap_or(0),
                span,
            });
        }
        if let Some(declared) = declared {
            match (index, declared.range) {
                (None, Some(_)) => {
                    return Err(LinkError::WholeBus {
                        net: name.to_owned(),
                        span,
                    });
                }
                (Some(bit), None) => {
                    return Err(LinkError::NotABus {
                        net: name.to_owned(),
                        index: bit,
                        span,
                    });
                }
                (Some(bit), Some(range)) if !range.contains(bit) => {
                    return Err(LinkError::BitOutOfRange {
                        net: name.to_owned(),
                        index: bit,
                        msb: range.msb,
                        lsb: range.lsb,
                        span,
                    });
                }
                _ => {}
            }
        }
        let id = NetId(self.nets.len());
        let direction = declared.and_then(|declared| declared.port);
        let mut net = BitNet {
            name: bit_name(name, index),
            span: declared.map_or(span, |declared| declared.span),
            implicit: declared.is_none(),
            port: direction,
            constant: None,
            driver: None,
            loads: Vec::new(),
        };
        if let Some(direction) = direction {
            if direction != Direction::Output {
                net.driver = Some(Terminal::Port(id));
            }
            if direction != Direction::Input {
                net.loads.push(Terminal::Port(id));
            }
        }
        self.nets.push(net);
        self.parent.push(id);
        self.bits.insert((name, index), id);
        Ok(id)
    }
}

/// The indices of `range` from its left index to its right one.
fn indices(range: Range) -> impl Iterator<Item = i64> {
    let step = if range.msb >= range.lsb { -1 } else { 1 };
    (0..range.width()).map(move |k| (range.msb as i128 + step as i128 * k as i128) as i64)
}

/// How a value is spelled, and where it is: from the start of its first
/// part to the end of its last.
fn placed(value: &Value<'_>) -> (String, Span) {
    let span = match value {
        Value::Net(reference) => reference.span,
        Value::Const(constant) => constant.span,
        Value::Concat(parts) => match (parts.first(), parts.last()) {
            (Some(first), Some(last)) => Span::new(placed(first).1.start, placed(last).1.end),
            _ => Span::new(Pos::START, Pos::START),
        },
    };
    (spelled_value(value), span)
}

/// How the left side of an assignment is spelled: the net, or the parts of
/// a concatenation between braces.
fn spelled_lvalue(lhs: &[NetRef<'_>]) -> String {
    match lhs {
        [reference] => spelled(reference),
        _ => format!(
            "{{{}}}",
            lhs.iter().map(spelled).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// How a value is spelled: the reference, the constant, or the parts of a
/// concatenation between braces.
fn spelled_value(value: &Value<'_>) -> String {
    match value {
        Value::Net(reference) => spelled(reference),
        Value::Const(constant) => constant.to_string(),
        Value::Concat(parts) => format!(
            "{{{}}}",
            parts
                .iter()
                .map(spelled_value)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// How a reference to a net is spelled: its name, with its select.
fn spelled(reference: &NetRef<'_>) -> String {
    let mut name = bit_name(reference.name, None);
    match reference.select {
        Select::Whole => {}
        Select::Bit(index) => name.push_str(&format!("[{index}]")),
        Select::Part(range) => name.push_str(&format!("[{}:{}]", range.msb, range.lsb)),
    }
    name
}

/// Canonical Verilog spelling keeps identifier characters separate from a select.
pub(crate) fn bit_name(identifier: &str, index: Option<i64>) -> String {
    let mut bytes = identifier.bytes();
    let simple = bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
        && !super::is_keyword(identifier);
    let mut name = if simple {
        identifier.to_owned()
    } else {
        format!("\\{identifier} ")
    };
    if let Some(index) = index {
        name.push_str(&format!("[{index}]"));
    }
    name
}

/// Whether a pin or port of `direction` drives the net it is tied to.
fn drives(direction: Direction) -> bool {
    direction != Direction::Input
}

/// Whether a pin or port of `direction` loads the net it is tied to.
fn loads(direction: Direction) -> bool {
    direction != Direction::Output
}

/// How a terminal is named in a diagnostic: the port for a port bit,
/// `instance.pin` for an instance pin.
fn name_of(nets: &[BitNet], instances: &[CellInstance<'_>], terminal: Terminal) -> String {
    match terminal {
        Terminal::Port(net) => nets[net.0].name.clone(),
        Terminal::Pin { instance, pin } => {
            format!(
                "{}.{}",
                instances[instance].name, instances[instance].pins[pin].pin.name
            )
        }
    }
}
