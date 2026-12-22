//! Extracted parasitics in the analysis: matches the `*D_NET` blocks of a
//! parsed [`Spef`] to the net bits of a linked [`Netlist`], and finds the
//! wire capacitance and the Elmore delays an annotated net bit gives
//! [`analyze_with_spef`](super::analyze_with_spef). What is read from a
//! file, and how its names are matched, is stated once, in the documentation
//! of the [`sta`](super) module.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::graph::{EdgeKind, TimingGraph};
use crate::netlist::{bit_name, NetId, Netlist, Terminal};
use crate::spef::{Connection, ConnectionKind, Header, Spef, TreeError};

/// What the `*D_NET` blocks of a SPEF file give the analysis.
pub(super) struct Annotation {
    /// The extracted capacitance in fF of each annotated net bit: every
    /// `*CAP` record of its block once, a coupling capacitor at its full
    /// value.
    pub caps: Vec<(NetId, f64)>,
    /// The Elmore delay in ps along each edge of the graph that is an
    /// annotated net bit, from its driver to the load the edge ends at;
    /// `None` along every other edge.
    pub delays: Vec<Option<f64>>,
}

/// Matches the blocks of `spef` to the net bits of `netlist`, whose timing
/// graph is `graph`.
///
/// `wire_loads` holds the net bits with a wire capacitance in the
/// constraints, by name, and `terminal_cap` gives the capacitance in fF with
/// which a load terminal charges its net bit: that of a pin, or the pin load
/// of an output port. The delay to a load is the first moment of the tree of
/// its block rooted at the driver of the net bit, with the capacitance of
/// every load terminal added at its node.
pub(super) fn annotate(
    netlist: &Netlist<'_>,
    graph: &TimingGraph<'_>,
    spef: &Spef,
    wire_loads: impl Fn(&str) -> bool,
    terminal_cap: impl Fn(Terminal) -> f64,
) -> Result<Annotation, AnnotationError> {
    let names = Names::of(netlist, &spef.header);
    let vertices: HashMap<Terminal, usize> = graph
        .vertices
        .iter()
        .enumerate()
        .map(|(v, vertex)| (vertex.terminal, v))
        .collect();
    let mut annotation = Annotation {
        caps: Vec::with_capacity(spef.nets.len()),
        delays: vec![None; graph.edges.len()],
    };
    let mut annotated = HashSet::new();
    for block in &spef.nets {
        let net = || block.name.clone();
        let id = names
            .net(&block.name)
            .ok_or_else(|| AnnotationError::UnknownNet { net: net() })?;
        let Some(bit) = netlist.nets.get(id.0) else {
            return Err(AnnotationError::UnknownNet { net: net() });
        };
        if !annotated.insert(id) {
            return Err(AnnotationError::DuplicateNet { net: net() });
        }
        if wire_loads(&bit.name) {
            return Err(AnnotationError::WireLoad { net: net() });
        }

        // The node of each terminal of the net bit, as the block names it.
        let mut nodes: HashMap<Terminal, &str> = HashMap::new();
        for connection in &block.connections {
            let pin = || connection.node.clone();
            let terminal =
                names
                    .terminal(connection)
                    .ok_or_else(|| AnnotationError::UnknownPin {
                        net: net(),
                        pin: pin(),
                    })?;
            if bit.driver != Some(terminal) && !bit.loads.contains(&terminal) {
                return Err(AnnotationError::ForeignPin {
                    net: net(),
                    pin: pin(),
                });
            }
            if nodes.insert(terminal, &connection.node).is_some() {
                return Err(AnnotationError::DuplicatePin {
                    net: net(),
                    pin: pin(),
                });
            }
        }
        let node = |terminal: Terminal| {
            nodes
                .get(&terminal)
                .copied()
                .ok_or_else(|| AnnotationError::MissingPin {
                    net: net(),
                    pin: netlist.name(terminal),
                })
        };
        // A terminal the netlist lists twice among the loads charges the
        // net bit once, as it does in the lumped load.
        let mut pin_caps = Vec::with_capacity(bit.loads.len());
        let mut counted = HashSet::new();
        for &load in &bit.loads {
            let at = node(load)?;
            if counted.insert(load) {
                pin_caps.push((at, terminal_cap(load)));
            }
        }
        annotation.caps.push((id, block.total_cap_ff()));

        let driver = bit.driver.map(node).transpose()?;
        let delays = block
            .elmore_delays_by(driver, &pin_caps, |name| names.rc_node(name))
            .map_err(|error| AnnotationError::NotATree { net: net(), error })?;
        for &load in &bit.loads {
            let (Some(&delay), Some(&vertex)) = (delays.get(node(load)?), vertices.get(&load))
            else {
                // An undriven net or the driver itself (an `inout` load).
                continue;
            };
            for &edge in &graph.vertices[vertex].fanin {
                if graph.edges[edge.0].kind == EdgeKind::Net(id) {
                    annotation.delays[edge.0] = Some(delay);
                }
            }
        }
    }
    Ok(annotation)
}

/// A bus select is separate from literal delimiters in an identifier.
type BitName<'a> = (Cow<'a, str>, Option<i64>);

#[derive(PartialEq, Eq, Hash)]
struct RcNode<'a> {
    owner: Option<BitName<'a>>,
    node: BitName<'a>,
}

/// The names of a netlist as a SPEF file with one header spells them.
struct Names<'a> {
    header: &'a Header,
    netlist: &'a Netlist<'a>,
    /// Each net bit by its Verilog spelling.
    nets: HashMap<&'a str, NetId>,
    /// Each instance by name.
    instances: HashMap<&'a str, usize>,
}

impl<'a> Names<'a> {
    fn of(netlist: &'a Netlist<'_>, header: &'a Header) -> Self {
        Self {
            header,
            netlist,
            nets: netlist
                .nets
                .iter()
                .enumerate()
                .map(|(id, bit)| (bit.name.as_str(), NetId(id)))
                .collect(),
            instances: netlist
                .instances
                .iter()
                .enumerate()
                .map(|(index, instance)| (instance.name.as_str(), index))
                .collect(),
        }
    }

    /// The net bit a net or a port of the file names.
    fn net(&self, name: &str) -> Option<NetId> {
        let (identifier, index) = self.bit(name)?;
        self.nets
            .get(bit_name(&identifier, index).as_str())
            .copied()
    }

    /// The port or the pin of the netlist that `connection` names.
    fn terminal(&self, connection: &Connection) -> Option<Terminal> {
        match connection.kind {
            ConnectionKind::Port => {
                let id = self.net(&connection.node)?;
                self.netlist.nets[id.0].port.map(|_| Terminal::Port(id))
            }
            ConnectionKind::InstancePin => {
                let (instance, pin) = self.split_pin(&connection.node)?;
                let &instance = self.instances.get(unescaped(instance)?.as_ref())?;
                // A library names a member of a bus with square brackets.
                let pin = match self.bit(pin)? {
                    (identifier, Some(index)) => Cow::Owned(format!("{identifier}[{index}]")),
                    (identifier, None) => identifier,
                };
                self.netlist.instances[instance]
                    .pins
                    .iter()
                    .position(|connected| connected.pin.name == pin)
                    .map(|pin| Terminal::Pin { instance, pin })
            }
        }
    }

    /// Identify a connection or internal RC node with the same delimiter and
    /// escape rules as netlist matching. Keep malformed names distinct by
    /// their original spelling.
    fn rc_node<'n>(&self, name: &'n str) -> Result<RcNode<'n>, &'n str> {
        let (owner, node) = match self.split_pin(name) {
            Some((owner, node)) => (Some(self.bit(owner).ok_or(name)?), node),
            None => (None, name),
        };
        Ok(RcNode {
            owner,
            node: self.bit(node).ok_or(name)?,
        })
    }

    /// The identifier and, for a bit of a bus, the index that `name` spells.
    /// `None` for a name that is empty or ends in a lone backslash.
    fn bit<'n>(&self, name: &'n str) -> Option<BitName<'n>> {
        match self.indexed(name) {
            Some((stem, index)) => Some((unescaped(stem)?, Some(index))),
            None => Some((unescaped(name)?, None)),
        }
    }

    /// What comes before the index of a name that ends in one, and the
    /// index: a decimal number between the bus delimiters of the header,
    /// neither of them behind a backslash.
    fn indexed<'n>(&self, name: &'n str) -> Option<(&'n str, i64)> {
        let (open, close) = self.header.bus_delimiter;
        let body = match close {
            Some(close) => name
                .strip_suffix(close)
                .filter(|body| !ends_escaped(body))?,
            None => name,
        };
        let digits = body.bytes().rev().take_while(u8::is_ascii_digit).count();
        let unsigned = body.len() - digits;
        let start = unsigned - usize::from(body[..unsigned].ends_with('-'));
        let stem = body[..start]
            .strip_suffix(open)
            .filter(|stem| !ends_escaped(stem))?;
        Some((stem, body[start..].parse().ok()?))
    }

    /// The instance and the pin either side of the last pin delimiter of
    /// `name` that no backslash escapes.
    fn split_pin<'n>(&self, name: &'n str) -> Option<(&'n str, &'n str)> {
        let mut at = None;
        let mut escaped = false;
        for (offset, c) in name.char_indices() {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == self.header.delimiter {
                at = Some(offset);
            }
        }
        let at = at?;
        Some((&name[..at], &name[at + self.header.delimiter.len_utf8()..]))
    }
}

/// Whether `text` ends in a backslash that escapes what follows it: an odd
/// number of them.
fn ends_escaped(text: &str) -> bool {
    text.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}

/// `name` without the backslashes that escape its characters. `None` for a
/// name that is empty or ends in a lone backslash.
fn unescaped(name: &str) -> Option<Cow<'_, str>> {
    if !name.contains('\\') {
        return (!name.is_empty()).then_some(Cow::Borrowed(name));
    }
    let mut plain = String::with_capacity(name.len());
    let mut chars = name.chars();
    while let Some(c) = chars.next() {
        plain.push(if c == '\\' { chars.next()? } else { c });
    }
    Some(Cow::Owned(plain))
}

/// Why a SPEF file does not annotate a netlist. `net` is the name of the
/// `*D_NET` block at fault and `pin` a connection, both as the file writes
/// them once its name map is expanded.
#[derive(Debug, Clone, PartialEq)]
pub enum AnnotationError {
    /// A `*D_NET` block names a net bit the design does not have.
    UnknownNet {
        /// The name of the block.
        net: String,
    },
    /// Two `*D_NET` blocks name one net bit of the design.
    DuplicateNet {
        /// The name of the second block.
        net: String,
    },
    /// A net bit has both a `*D_NET` block and a wire capacitance in the
    /// constraints, which would count its wire twice.
    WireLoad {
        /// The name of the block.
        net: String,
    },
    /// A `*CONN` record names a port or an instance pin the design does not
    /// have.
    UnknownPin {
        /// The name of the block.
        net: String,
        /// The connection.
        pin: String,
    },
    /// A `*CONN` record names a port or a pin of the design that the netlist
    /// does not tie to this net bit.
    ForeignPin {
        /// The name of the block.
        net: String,
        /// The connection.
        pin: String,
    },
    /// Two `*CONN` records of one block name one port or pin of the design.
    DuplicatePin {
        /// The name of the block.
        net: String,
        /// The second connection.
        pin: String,
    },
    /// The netlist ties a port or a pin to the net bit, and no `*CONN`
    /// record of its block names it.
    MissingPin {
        /// The name of the block.
        net: String,
        /// The port, or `instance.pin`, as [`Netlist::name`] writes it.
        ///
        /// [`Netlist::name`]: crate::netlist::Netlist::name
        pin: String,
    },
    /// The RC network of a block does not form a valid resistive tree.
    NotATree {
        /// The name of the block.
        net: String,
        /// What is wrong with the network.
        error: TreeError,
    },
}

impl fmt::Display for AnnotationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownNet { net } => write!(f, "no net {net:?} for a SPEF net"),
            Self::DuplicateNet { net } => {
                write!(
                    f,
                    "SPEF net {net:?} names a net that already has parasitics"
                )
            }
            Self::WireLoad { net } => write!(
                f,
                "net {net:?} has both SPEF parasitics and a wire capacitance in the constraints"
            ),
            Self::UnknownPin { net, pin } => {
                write!(
                    f,
                    "SPEF net {net:?} connects {pin:?}, which the design does not have"
                )
            }
            Self::ForeignPin { net, pin } => write!(
                f,
                "SPEF net {net:?} connects {pin:?}, which the netlist does not tie to that net"
            ),
            Self::DuplicatePin { net, pin } => {
                write!(f, "SPEF net {net:?} connects {pin:?} twice")
            }
            Self::MissingPin { net, pin } => write!(
                f,
                "SPEF net {net:?} does not connect {pin:?}, which the netlist ties to that net"
            ),
            Self::NotATree { net, error } => {
                write!(f, "SPEF net {net:?} is not a resistive tree: {error}")
            }
        }
    }
}

impl std::error::Error for AnnotationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::NotATree { error, .. } => Some(error),
            _ => None,
        }
    }
}
