//! Link step: a [`Module`], or a [`Design`] of several, resolved against a
//! [`Library`].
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
//! # Hierarchy
//!
//! [`link_design`] links a top module of a [`Design`] and every module it
//! instantiates, depth first and in source order, into one flat [`Netlist`].
//! An instance whose name is a cell of the library is that cell, even when
//! the design also has a module of the name, as OpenSTA 3.1.0 has it (run as
//! a black box, on a netlist that defines a module `INV`); only a name the
//! library lacks is looked up among the modules.
//!
//! The names of what a module instance holds are its path joined by `/`:
//! the leaf instance `u_sub/u_leaf`, the net bit `u_sub/w[3]`. In
//! [`BitNet::name`] each part keeps its Verilog spelling, so the escaped net
//! `\a.b ` of `u_sub` is `u_sub/\a.b `. Two names that flatten to one, as
//! the escaped `\a/b ` next to `b` inside `a`, are a
//! [`LinkError::NameCollision`].
//!
//! Each port bit of a module instance is a net bit of its own, `u_sub/a`,
//! joined to what the instance connects to it as an assignment joins two
//! bits, so it is listed among the [`Netlist::aliases`] of that wire. The
//! connection may be a net, a part select, a concatenation or, on an input
//! port, a constant; its width must be that of the port, except that a
//! constant on its own is sized to the port. A port left open, `.P()`, or
//! not named at all, is joined to nothing.
//!
//! A module that instantiates itself, directly or not, is a
//! [`LinkError::Recursion`]. The expansion is bounded: at most 128 levels
//! below the top and at most 2^22 declarations, instances and net bit references
//! ([`LinkError::TooLarge`]).
//!
//! Nothing here panics on input. What cannot be resolved is a [`LinkError`]
//! with the span of the name at fault.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::Range as Indices;

use super::{Assign, Constant, Design, Instance, Module, NetRef, Port, Range, Select, Value};
use crate::liberty::{Cell, Direction, Pin, Pos};
use crate::liberty::{Library, Span};

/// The most bits a port, or one side of an assignment, may have: each becomes
/// a net bit.
const MAX_BUS_BITS: u128 = 1 << 16;

/// The most module instances one inside another below the top.
const MAX_DEPTH: usize = 128;

/// The most declarations, instances and net bit references that expanding a
/// hierarchy may take in all.
const MAX_EXPANSION: usize = 1 << 22;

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
    Linker::new(module, library, HashMap::new()).run()
}

/// Links the module `top` of `design` against `library`, with every module it
/// instantiates: the flat netlist of the hierarchy under it.
///
/// Without `top`, the top is the one module that no module instantiates; a
/// module named like a library cell is not a candidate unless it is the only
/// module of the design.
///
/// # Errors
///
/// Returns a [`LinkError`] for every reason [`link`] does, and when `top`
/// names no module, when no module or more than one could be the top, when a
/// module instance names a port its module does not have or connects it at
/// another width, when a module instantiates itself, when two names flatten
/// to one, or when the expansion passes its bounds.
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link_design, parse};
///
/// let library_src = r#"
///   library (demo) {
///     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     cell (INV) { pin (A) { direction : input; } pin (ZN) { direction : output; } }
///   }
/// "#;
/// let library = Library::from_ast(&parse_library(library_src)?)?;
/// let netlist_src = "module sub (i, o);\n  input i;\n  output o;\n  INV u (.A(i), .ZN(o));\nendmodule\nmodule top (a, b);\n  input a;\n  output b;\n  sub s (.i(a), .o(b));\nendmodule\n";
/// let netlist = link_design(&parse(netlist_src)?, None, &library)?;
///
/// assert_eq!(netlist.module, "top");
/// assert_eq!(netlist.instances[0].name, "s/u");
/// let a = netlist.net("a").expect("the port");
/// let names: Vec<&str> = netlist
///     .aliases(netlist.net_id("s/i").expect("the port of s"))
///     .iter()
///     .map(|&net| netlist.nets[net.0].name.as_str())
///     .collect();
/// assert_eq!(names, ["a", "s/i"]);
/// assert_eq!(netlist.name(a.driver.expect("a driver")), "a");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn link_design<'lib>(
    design: &Design<'_>,
    top: Option<&str>,
    library: &'lib Library,
) -> Result<Netlist<'lib>, LinkError> {
    let modules: HashMap<&str, &Module<'_>> = design
        .modules
        .iter()
        .map(|module| (module.name, module))
        .collect();
    let top = match top {
        Some(name) => *modules.get(name).ok_or_else(|| LinkError::UnknownTop {
            name: name.to_owned(),
            span: design.span,
        })?,
        None => root(design, library)?,
    };
    Linker::new(top, library, modules).run()
}

/// The one module of `design` that could be its top.
fn root<'d, 'a>(design: &'d Design<'a>, library: &Library) -> Result<&'d Module<'a>, LinkError> {
    if let [module] = design.modules.as_slice() {
        return Ok(module);
    }
    let instantiated: HashSet<&str> = design
        .modules
        .iter()
        .flat_map(|module| &module.instances)
        .map(|instance| instance.cell)
        .filter(|cell| library.cell(cell).is_none())
        .collect();
    let roots: Vec<&Module<'a>> = design
        .modules
        .iter()
        .filter(|module| !instantiated.contains(module.name) && library.cell(module.name).is_none())
        .collect();
    match roots.as_slice() {
        [module] => Ok(module),
        [] => Err(LinkError::NoTop { span: design.span }),
        [_, second, ..] => Err(LinkError::AmbiguousTop {
            modules: roots.iter().map(|module| module.name.to_owned()).collect(),
            span: second.name_span,
        }),
    }
}

/// What a netlist linked from several modules keeps of its hierarchy.
#[derive(Debug, Clone, PartialEq, Default)]
struct Hierarchy {
    /// For each instance, where in its name the `/` between two levels are.
    breaks: Vec<Vec<usize>>,
    /// Each net bit by its path, its identifiers as they are and joined by
    /// `/`, and its bit index.
    nets: HashMap<(String, Option<i64>), NetId>,
    /// The paths of the module instances.
    modules: HashSet<String>,
    /// Each port bit of a module instance, by its path as a pin, `u_sub/a` or
    /// `u_sub/b[0]`.
    pins: HashMap<String, HierarchicalPin>,
}

/// One port bit of a module instance.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HierarchicalPin {
    /// The net bit inside the module instance.
    pub(crate) net: NetId,
    /// The leaf instances inside the module instance.
    pub(crate) inside: Indices<usize>,
}

/// A module linked against a library: its instances resolved to cells and its
/// net bits with their drivers and loads.
#[derive(Debug, Clone, PartialEq)]
pub struct Netlist<'lib> {
    /// The name of the module, the top one of a hierarchy.
    pub module: String,
    /// The instances of the module, in source order, each with its cell.
    pub instances: Vec<CellInstance<'lib>>,
    /// The net bits: first the port bits in port order, a bus port from the
    /// left index of its range to the right one, then the scalar nets in
    /// declaration order, then every other bit in the order a connection or
    /// an assignment first names it.
    pub nets: Vec<BitNet>,
    /// The library the module was linked against, which its cells come from.
    /// A cell of it that no instance names can still matter: the driving
    /// cell of an input port ([`chronos::sdc`](crate::sdc)).
    pub library: &'lib Library,
    /// The wires: each the net bits the assignments join, by rising index.
    wires: Vec<Vec<NetId>>,
    /// The index in `wires` of the wire of each net bit.
    wire_of: Vec<usize>,
    /// What is left of the hierarchy; `None` for a netlist of one module.
    hierarchy: Option<Box<Hierarchy>>,
}

impl<'lib> Netlist<'lib> {
    /// The same nets with the same instances and connections bound to `library`.
    pub(crate) fn with_instances<'a>(
        &self,
        instances: Vec<CellInstance<'a>>,
        library: &'a Library,
    ) -> Netlist<'a> {
        Netlist {
            module: self.module.clone(),
            instances,
            nets: self.nets.clone(),
            library,
            wires: self.wires.clone(),
            wire_of: self.wire_of.clone(),
            hierarchy: self.hierarchy.clone(),
        }
    }

    /// Looks up the Verilog spelling in [`BitNet::name`], including the final
    /// space for an escaped scalar identifier.
    pub fn net(&self, name: &str) -> Option<&BitNet> {
        self.nets.iter().find(|net| net.name == name)
    }

    /// The index of the net bit that [`Netlist::net`] finds.
    pub fn net_id(&self, name: &str) -> Option<NetId> {
        self.nets.iter().position(|net| net.name == name).map(NetId)
    }

    /// Whether the netlist was linked from more than one module.
    pub(crate) fn is_hierarchical(&self) -> bool {
        self.hierarchy.is_some()
    }

    /// The net bit of a hierarchical netlist whose path, identifiers as they
    /// are and joined by `/`, and bit index these are.
    pub(crate) fn net_by_path(&self, path: &str, index: Option<i64>) -> Option<NetId> {
        self.hierarchy
            .as_ref()?
            .nets
            .get(&(path.to_owned(), index))
            .copied()
    }

    /// Whether `path` is that of a module instance.
    pub(crate) fn is_module_instance(&self, path: &str) -> bool {
        self.hierarchy
            .as_ref()
            .is_some_and(|hierarchy| hierarchy.modules.contains(path))
    }

    /// The port bit of a module instance that `path` names as a pin.
    pub(crate) fn hierarchical_pin(&self, path: &str) -> Option<&HierarchicalPin> {
        self.hierarchy.as_ref()?.pins.get(path)
    }

    /// The identifiers of the path of instance `instance`, from the top down:
    /// its name alone, unless a module instance holds it.
    pub(crate) fn instance_path(&self, instance: usize) -> Vec<&str> {
        let name = self.instances[instance].name.as_str();
        let breaks = self
            .hierarchy
            .as_ref()
            .and_then(|hierarchy| hierarchy.breaks.get(instance))
            .map_or(&[][..], Vec::as_slice);
        let mut start = 0;
        let mut parts = Vec::with_capacity(breaks.len() + 1);
        for &end in breaks {
            parts.push(&name[start..end]);
            start = end + 1;
        }
        parts.push(&name[start..]);
        parts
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
    /// A connection of a module instance to a port its module does not
    /// have.
    UnknownPort {
        /// The path of the module instance.
        instance: String,
        /// The module it instantiates.
        module: String,
        /// The port name as written.
        port: String,
        /// The port name.
        span: Span,
    },
    /// A connection of another width than the port of the module instance.
    PortWidthMismatch {
        /// The path of the module instance.
        instance: String,
        /// The port.
        port: String,
        /// The bits of the port.
        port_width: u64,
        /// The bits connected to it.
        width: u64,
        /// The connection.
        span: Span,
    },
    /// A module that instantiates itself, directly or not.
    Recursion {
        /// The module.
        module: String,
        /// The path of the instance that closes the cycle.
        instance: String,
        /// The module name of that instance.
        span: Span,
    },
    /// The top named is no module of the design.
    UnknownTop {
        /// The name asked for.
        name: String,
        /// The design.
        span: Span,
    },
    /// No top is named and every module is instantiated or is a library
    /// cell's namesake.
    NoTop {
        /// The design.
        span: Span,
    },
    /// No top is named and several modules could be it.
    AmbiguousTop {
        /// Those modules, in source order.
        modules: Vec<String>,
        /// The name of the second.
        span: Span,
    },
    /// Two instances or nets of different module instances whose paths are
    /// one string.
    NameCollision {
        /// The path.
        name: String,
        /// The second declaration or reference.
        span: Span,
    },
    /// A hierarchy too deep or too large to expand.
    TooLarge {
        /// What passed its bound: `levels` or `objects`.
        what: &'static str,
        /// The bound.
        limit: usize,
        /// Where it was passed.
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
            | Self::TooWide { span, .. }
            | Self::UnknownPort { span, .. }
            | Self::PortWidthMismatch { span, .. }
            | Self::Recursion { span, .. }
            | Self::UnknownTop { span, .. }
            | Self::NoTop { span }
            | Self::AmbiguousTop { span, .. }
            | Self::NameCollision { span, .. }
            | Self::TooLarge { span, .. } => *span,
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
            Self::UnknownPort {
                instance,
                module,
                port,
                ..
            } => write!(
                f,
                "instance {instance:?}: module {module:?} has no port {port:?}"
            ),
            Self::PortWidthMismatch {
                instance,
                port,
                port_width,
                width,
                ..
            } => write!(
                f,
                "port {port:?} of instance {instance:?} is {port_width} bits wide, but {width} are connected"
            ),
            Self::Recursion {
                module, instance, ..
            } => write!(
                f,
                "module {module:?} instantiates itself at instance {instance:?}"
            ),
            Self::UnknownTop { name, .. } => write!(f, "no module {name:?} in the netlist"),
            Self::NoTop { .. } => write!(f, "no module is a top: name one"),
            Self::AmbiguousTop { modules, .. } => write!(
                f,
                "several modules could be the top, {}: name one",
                modules.join(", ")
            ),
            Self::NameCollision { name, .. } => write!(
                f,
                "two objects of the flattened netlist are named {name:?}"
            ),
            Self::TooLarge { what, limit, .. } => {
                write!(f, "the hierarchy expands to more than {limit} {what}")
            }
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

/// The names of one module while it is linked: of the top, or of one module
/// instance.
struct Scope<'a> {
    module: &'a Module<'a>,
    /// A number of its own, to tell one scope's names from another's.
    id: usize,
    /// The path of the module instance with a `/` after it, the identifiers
    /// as they are; empty for the top.
    path: String,
    /// Where the `/` of `path` are.
    breaks: Vec<usize>,
    /// The same path with each identifier in its Verilog spelling.
    spelled: String,
    declared: HashMap<&'a str, Declared>,
    bits: HashMap<(&'a str, Option<i64>), NetId>,
}

impl<'a> Scope<'a> {
    /// The scope of `module`, whose ports are ports of the design only at
    /// the top.
    fn new(module: &'a Module<'a>, id: usize, top: bool) -> Self {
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
            entry.port = top.then_some(port.direction);
        }
        Scope {
            module,
            id,
            path: String::new(),
            breaks: Vec::new(),
            spelled: String::new(),
            declared,
            bits: HashMap::new(),
        }
    }
}

/// A module instance whose body is being linked.
struct Opened<'a> {
    /// The scope that holds the instance.
    outer: Scope<'a>,
    /// The first of its leaf instances.
    first: usize,
    /// What is left to link of `outer`.
    items: std::vec::IntoIter<Item<'a>>,
}

struct Linker<'a, 'lib> {
    library: &'lib Library,
    /// The modules an instance may name; none when one module is linked.
    modules: HashMap<&'a str, &'a Module<'a>>,
    scope: Scope<'a>,
    /// The modules of the scopes down to the current one.
    open: Vec<&'a str>,
    /// The ports of each module instantiated so far, by name.
    ports: HashMap<&'a str, HashMap<&'a str, &'a Port<'a>>>,
    /// The paths taken, each with the scope that took it.
    taken: HashMap<String, usize>,
    /// How many scopes there have been.
    scopes: usize,
    /// How much expanding has taken so far.
    spent: usize,
    hierarchy: Hierarchy,
    instances: Vec<CellInstance<'lib>>,
    nets: Vec<BitNet>,
    /// The bit that heads the group of each net bit among the bits the
    /// assignments join: the bit itself until one does, then the lowest bit
    /// of its group.
    parent: Vec<NetId>,
}

impl<'a, 'lib> Linker<'a, 'lib> {
    fn new(
        module: &'a Module<'a>,
        library: &'lib Library,
        modules: HashMap<&'a str, &'a Module<'a>>,
    ) -> Self {
        Linker {
            library,
            modules,
            scope: Scope::new(module, 0, true),
            open: vec![module.name],
            ports: HashMap::new(),
            taken: HashMap::new(),
            scopes: 1,
            spent: 0,
            hierarchy: Hierarchy::default(),
            instances: Vec::with_capacity(module.instances.len()),
            nets: Vec::new(),
            parent: Vec::new(),
        }
    }

    /// Counts `count` objects against the bound of an expansion, which only
    /// a netlist that may have a hierarchy has.
    fn spend(&mut self, count: usize, span: Span) -> Result<(), LinkError> {
        if self.modules.is_empty() {
            return Ok(());
        }
        self.spent = self.spent.saturating_add(count);
        if self.spent > MAX_EXPANSION {
            return Err(LinkError::TooLarge {
                what: "objects",
                limit: MAX_EXPANSION,
                span,
            });
        }
        Ok(())
    }

    /// Takes the path of `name` in the current scope, which no other scope
    /// may have taken.
    fn take(&mut self, name: &str, span: Span) -> Result<(), LinkError> {
        if self.modules.is_empty() {
            return Ok(());
        }
        let path = format!("{}{name}", self.scope.path);
        match self.taken.get(&path) {
            Some(&scope) if scope != self.scope.id => {
                Err(LinkError::NameCollision { name: path, span })
            }
            Some(_) => Ok(()),
            None => {
                self.taken.insert(path, self.scope.id);
                Ok(())
            }
        }
    }

    fn run(mut self) -> Result<Netlist<'lib>, LinkError> {
        self.declare()?;
        self.body()?;
        Ok(self.finish())
    }

    /// Makes the net bits of the ports and of the scalar nets of the current
    /// scope.
    fn declare(&mut self) -> Result<(), LinkError> {
        let module = self.scope.module;
        self.spend(module.ports.len() + module.nets.len(), module.name_span)?;
        for port in &module.ports {
            self.declared_bits(port.name, port.range, port.name_span)?;
        }
        for net in &module.nets {
            if net.range.is_none() {
                self.bit(net.name, None, net.name_span)?;
            }
        }
        Ok(())
    }

    /// Links the instances and the assignments of the current scope, and of
    /// every module instance below it, depth first. The open module instances
    /// are kept on a stack of their own, so that a deep hierarchy takes no
    /// deeper one of the thread.
    fn body(&mut self) -> Result<(), LinkError> {
        let mut items = self.items().into_iter();
        let mut open: Vec<Opened<'a>> = Vec::new();
        loop {
            match items.next() {
                Some(Item::Instance(instance)) => {
                    if let Some(mut child) = self.link_instance(instance)? {
                        let inner = self.items().into_iter();
                        child.items = std::mem::replace(&mut items, inner);
                        open.push(child);
                    }
                }
                Some(Item::Assign(assign)) => self.link_assign(assign)?,
                None => match open.pop() {
                    Some(child) => items = self.close(child)?,
                    None => return Ok(()),
                },
            }
        }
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
            .scope
            .module
            .instances
            .iter()
            .map(Item::Instance)
            .chain(self.scope.module.assigns.iter().map(Item::Assign))
            .collect();
        items.sort_by_key(|item| match item {
            Item::Instance(instance) => instance.span.start.offset,
            Item::Assign(assign) => assign.span.start.offset,
        });
        items
    }

    fn link_instance(
        &mut self,
        instance: &'a Instance<'a>,
    ) -> Result<Option<Opened<'a>>, LinkError> {
        self.spend(1, instance.name_span)?;
        let Some(cell) = self.library.cell(instance.cell) else {
            let Some(&module) = self.modules.get(instance.cell) else {
                return Err(LinkError::UnknownCell {
                    cell: instance.cell.to_owned(),
                    span: instance.cell_span,
                });
            };
            return self.open_module(instance, module).map(Some);
        };
        self.take(instance.name, instance.name_span)?;
        let index = self.instances.len();
        let name = format!("{}{}", self.scope.path, instance.name);
        if !self.modules.is_empty() {
            self.hierarchy.breaks.push(self.scope.breaks.clone());
        }
        self.instances.push(CellInstance {
            name: name.clone(),
            name_span: instance.name_span,
            cell,
            pins: Vec::with_capacity(instance.connections.len()),
            span: instance.span,
        });
        for connection in &instance.connections {
            let pin = cell
                .pin(connection.pin)
                .ok_or_else(|| LinkError::UnknownPin {
                    instance: name.clone(),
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
                    instance: name.clone(),
                    pin: connection.pin.to_owned(),
                    span: connection.pin_span,
                });
            }
            if pin.direction == Direction::Internal {
                return Err(LinkError::InternalPin {
                    instance: name.clone(),
                    cell: cell.name.clone(),
                    pin: connection.pin.to_owned(),
                    span: connection.pin_span,
                });
            }
            if drives(pin.direction) && matches!(connection.value, Some(Value::Const(_))) {
                return Err(LinkError::ConstantOutput {
                    instance: name.clone(),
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
        Ok(None)
    }

    /// Makes the scope of the instance of a module the current one, with the
    /// net bits of its ports joined to what is connected to them; its body is
    /// still to be linked.
    fn open_module(
        &mut self,
        instance: &'a Instance<'a>,
        module: &'a Module<'a>,
    ) -> Result<Opened<'a>, LinkError> {
        let name = format!("{}{}", self.scope.path, instance.name);
        if self.open.contains(&module.name) {
            return Err(LinkError::Recursion {
                module: module.name.to_owned(),
                instance: name,
                span: instance.cell_span,
            });
        }
        if self.open.len() > MAX_DEPTH {
            return Err(LinkError::TooLarge {
                what: "levels",
                limit: MAX_DEPTH,
                span: instance.cell_span,
            });
        }
        self.take(instance.name, instance.name_span)?;
        self.hierarchy.modules.insert(name.clone());

        // What is connected, read among the names of this scope, whose net
        // bits are thereby made first and head their wires.
        let ports = self
            .ports
            .entry(module.name)
            .or_insert_with(|| module.ports.iter().map(|port| (port.name, port)).collect());
        let mut named = Vec::with_capacity(instance.connections.len());
        let mut seen = HashSet::new();
        for connection in &instance.connections {
            let Some(&port) = ports.get(connection.pin) else {
                return Err(LinkError::UnknownPort {
                    instance: name,
                    module: module.name.to_owned(),
                    port: connection.pin.to_owned(),
                    span: connection.pin_span,
                });
            };
            if !seen.insert(port.name) {
                return Err(LinkError::DuplicatePin {
                    instance: name,
                    pin: connection.pin.to_owned(),
                    span: connection.pin_span,
                });
            }
            named.push((port, connection));
        }
        let mut connected = Vec::with_capacity(named.len());
        for (port, connection) in named {
            let Some(value) = &connection.value else {
                continue;
            };
            let port_width = port.range.map_or(1, Range::width);
            self.check_width(port.name, port_width, connection.span)?;
            let bits: Vec<Bit> = match value {
                // Sized to the port, from its leftmost bit to its rightmost.
                Value::Const(constant) => (0..port_width as usize)
                    .rev()
                    .map(|index| Bit::Const(constant.extended_bit(index)))
                    .collect(),
                _ => {
                    let width = self.value_width(value);
                    if width != port_width {
                        return Err(LinkError::PortWidthMismatch {
                            instance: name,
                            port: port.name.to_owned(),
                            port_width: port_width as u64,
                            width: u64::try_from(width).unwrap_or(u64::MAX),
                            span: connection.span,
                        });
                    }
                    self.expanded_value(value)?
                }
            };
            self.spend(bits.len(), connection.span)?;
            if port.direction != Direction::Input
                && bits.iter().any(|bit| matches!(bit, Bit::Const(_)))
            {
                return Err(LinkError::ConstantOutput {
                    instance: name,
                    pin: port.name.to_owned(),
                    span: connection.span,
                });
            }
            connected.push((port, bits, connection.span));
        }

        let mut scope = Scope::new(module, self.scopes, false);
        self.scopes += 1;
        scope.breaks = self.scope.breaks.clone();
        scope.breaks.push(name.len());
        scope.spelled = format!("{}{}/", self.scope.spelled, bit_name(instance.name, None));
        scope.path = format!("{name}/");
        let outer = std::mem::replace(&mut self.scope, scope);
        self.open.push(module.name);
        let first = self.instances.len();
        self.declare()?;
        for (port, bits, span) in connected {
            for (inner, outer) in self.port_bits(port)?.into_iter().zip(bits) {
                match outer {
                    Bit::Net(outer) => self.join(outer, inner.1, span)?,
                    Bit::Const(constant) => self.tie(inner.1, constant, span)?,
                }
            }
        }
        Ok(Opened {
            outer,
            first,
            items: Vec::new().into_iter(),
        })
    }

    /// Leaves the current module instance once its body is linked, and gives
    /// back what is left to link of the scope that holds it.
    fn close(&mut self, opened: Opened<'a>) -> Result<std::vec::IntoIter<Item<'a>>, LinkError> {
        for port in &self.scope.module.ports {
            for (index, net) in self.port_bits(port)? {
                let mut pin = format!("{}{}", self.scope.path, port.name);
                if let Some(index) = index {
                    pin.push_str(&format!("[{index}]"));
                }
                let inside = opened.first..self.instances.len();
                self.hierarchy
                    .pins
                    .insert(pin, HierarchicalPin { net, inside });
            }
        }
        self.open.pop();
        self.scope = opened.outer;
        Ok(opened.items)
    }

    /// The bits of a port of the current scope, from the left index of its
    /// range to the right one.
    fn port_bits(&mut self, port: &'a Port<'a>) -> Result<Vec<(Option<i64>, NetId)>, LinkError> {
        match port.range {
            None => Ok(vec![(None, self.bit(port.name, None, port.name_span)?)]),
            Some(range) => indices(range)
                .map(|index| {
                    let net = self.bit(port.name, Some(index), port.name_span)?;
                    Ok((Some(index), net))
                })
                .collect(),
        }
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
    fn link_assign(&mut self, assign: &'a Assign<'a>) -> Result<(), LinkError> {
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
                .scope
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
                .scope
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
                    .scope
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
            module: self.scope.module.name.to_owned(),
            instances: self.instances,
            nets: self.nets,
            library: self.library,
            wires,
            wire_of,
            // Only a module instance has made a scope beyond the top's.
            hierarchy: (self.scopes > 1).then(|| Box::new(self.hierarchy)),
        }
    }

    /// The net bit that `name`, with the optional `index` of a bit select,
    /// stands for; it is created on first use.
    fn bit(&mut self, name: &'a str, index: Option<i64>, span: Span) -> Result<NetId, LinkError> {
        self.spend(1, span)?;
        if let Some(&id) = self.scope.bits.get(&(name, index)) {
            return Ok(id);
        }
        let declared = self.scope.declared.get(name).copied();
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
        self.take(name, span)?;
        let id = NetId(self.nets.len());
        if !self.modules.is_empty() {
            let path = format!("{}{name}", self.scope.path);
            self.hierarchy.nets.insert((path, index), id);
        }
        let direction = declared.and_then(|declared| declared.port);
        let mut net = BitNet {
            name: format!("{}{}", self.scope.spelled, bit_name(name, index)),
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
        self.scope.bits.insert((name, index), id);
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
