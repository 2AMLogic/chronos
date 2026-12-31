//! Extracted parasitics in the analysis: matches the `*D_NET` blocks of a
//! parsed [`Spef`] to the net bits of a linked [`Netlist`], and finds the
//! wire capacitance and the wire an annotated net bit gives
//! [`analyze_with_spef`](super::analyze_with_spef) under a [`WireModel`].
//! What is read from a file, and how its names are matched, is stated once,
//! in the documentation of the [`sta`](super) module.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use crate::graph::TimingGraph;
use crate::netlist::{bit_name, NetId, Netlist, Terminal};
use crate::spef::names::unescaped;
use crate::spef::{
    Connection, ConnectionKind, Header, NameDelimiters, PiModel, Spef, TreeDelay, TreeError,
};

use super::{Transition, EDGES_BY_INDEX};

macro_rules! wire_models {
    ($($(#[$attr:meta])* $variant:ident => $name:literal,)+) => {
        /// How the wire of a net bit with extracted parasitics acts on an edge that
        /// crosses it.
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum WireModel {
            $($(#[$attr])* $variant,)+
        }

        impl WireModel {
            /// All wire models in declaration order, starting with the default.
            pub const ALL: [Self; [$($name),+].len()] = [$(Self::$variant),+];

            /// The spelling accepted by `--wire-model`.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                }
            }
        }
    };
}

wire_models! {
    /// The wire delays the edge by the Elmore delay of the load and leaves
    /// its slew as it is. The default, and the model of
    /// [`analyze_with_spef`](super::analyze_with_spef).
    #[default]
    Elmore => "elmore",
    /// The wire delays the edge by the two-moment estimate of the 50 % delay
    /// of its step response, and slows the edge down: the 10–90 % transition
    /// of that response adds to the slew at the driver in quadrature
    /// ([`combine_slews_ps`](crate::spef::combine_slews_ps)), once the
    /// driver's slew is put on the same thresholds
    /// ([`AnalysisOptions::slew_thresholds`](super::AnalysisOptions::slew_thresholds)).
    ///
    /// The delay is that of the response to an ideal step: a driver that
    /// switches slowly makes the 50 % crossing later than this, nearer the
    /// Elmore delay. The estimates are poor at a load near the driver and
    /// beside a much heavier one
    /// ([`Net::two_moment_delays_ps`](crate::spef::Net::two_moment_delays_ps),
    /// "Where the estimates are poor").
    TwoMoment => "two-moment",
    /// The two-moment model behind a ramp: the slew at the driver, between the
    /// thresholds of the library, is taken as that of a linear edge of the
    /// full swing, and the wire gives the 50 % delay and the transition
    /// between the same thresholds of the response to that edge
    /// ([`TreeDelay::ramp_response`](crate::spef::TreeDelay::ramp_response)).
    /// The delay therefore differs between edges and between analyses.
    TwoMomentRamp => "two-moment-ramp",
    /// The wire delays the edge and leaves its slew as [`WireModel::Elmore`]
    /// does, and the resistance of the wire shields part of the net from its
    /// driver: the delay and transition tables of the driver are read at an
    /// effective capacitance, computed from the pi model of the net and the
    /// slope of the delay table, which for the delay lies below the total
    /// capacitance of the net. The `ceff` module of the analysis states the
    /// model, the iteration and the failure policy. The reported load of the
    /// net is still its total capacitance. Not the default.
    EffectiveCapacitance => "effective-capacitance",
    /// As [`WireModel::EffectiveCapacitance`], and the source behind the
    /// driver resistance is a ramp whose start and duration are fitted to
    /// the delay and the transition tables of the arc at the effective loads,
    /// so that the driver switches with its own transition instead of as a
    /// step (Dartu, Menezes, Qian and Pillage). Where the table gives no
    /// ramp, or the arc no transition table, the source is a step. The
    /// `ceff` module of the analysis states the fit, the iteration and the
    /// failure policy. Not the default.
    EffectiveCapacitanceRamp => "effective-capacitance-ramp",
    /// As [`WireModel::EffectiveCapacitanceRamp`], and the wire from the
    /// driver to each load is timed as under [`WireModel::TwoMomentRamp`]:
    /// driven by the slew the fitted model states at the driver, the
    /// transition table at its effective load, taken as a linear edge of the
    /// full swing. So the driver switches with its own transition and sees
    /// of its net what that lets it, and the wire behind it delays and slows
    /// the edge by the two-moment response to that edge. Where the solve
    /// falls back to the total capacitance the net is timed as under
    /// [`WireModel::TwoMomentRamp`]; where the fit gives no ramp the wire is
    /// driven by the slew the transition table states at the loads of the
    /// step. A net without resistance is a lump, exactly. Not the default.
    EffectiveCapacitanceRampWire => "effective-capacitance-ramp-wire",
}

/// What the wire of an annotated net bit does to an edge along one net edge
/// of the graph, under each [`WireModel`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Wire {
    /// The Elmore delay in ps to the load.
    Elmore(f64),
    /// The step response at the load.
    Step(TreeDelay),
    /// The moments at the load, to be met with the ramp of the driver.
    Ramp(TreeDelay),
}

/// What the `*D_NET` blocks of a SPEF file give the analysis.
pub(super) struct Annotation {
    /// Explicit or extracted wire capacitances in fF, at the first [`NetId`]
    /// of each wire. Each annotated wire counts its `*CAP` records once,
    /// with coupling capacitances counted at their full value.
    pub caps: Vec<Option<f64>>,
    /// The wire response for each transition at each annotated receiver vertex,
    /// even when its net edge is disabled.
    pub wire_to: Vec<[Option<Wire>; 2]>,
    /// Under [`WireModel::EffectiveCapacitance`],
    /// [`WireModel::EffectiveCapacitanceRamp`] and
    /// [`WireModel::EffectiveCapacitanceRampWire`], the pi model of the
    /// admittance each annotated net bit with a driver presents at the
    /// driver's node, including the capacitance of every load terminal, by
    /// transition and [`NetId`]. Empty under the other models and when no
    /// block has a driver.
    pub pi: [Vec<Option<PiModel>>; 2],
}

/// Matches the blocks of `spef` to the net bits of `netlist`, whose timing
/// graph is `graph`, and times each wire under `model`.
///
/// `wire` holds the explicit capacitance in fF of each wire at its first
/// net bit. [`Annotation::caps`] adds the extracted totals in the same slots
/// and leaves other wires' loads as they were. `terminal_cap` gives each load
/// terminal's capacitance in fF for the current transition: that of a pin
/// or the pin load of an output port. The tree of a block is rooted at the driver
/// of its net bit, with the capacitance of every load terminal added at
/// its node. A block is refused when one of those capacitances is negative
/// or not finite.
///
/// Under [`WireModel::Elmore`], [`WireModel::EffectiveCapacitance`] and
/// [`WireModel::EffectiveCapacitanceRamp`] the delay to a load is the first
/// moment of the tree and nothing else; under [`WireModel::TwoMoment`] it is
/// the two-moment estimate of the 50 % delay of the step response, with the
/// 10–90 % transition of that response. [`WireModel::TwoMomentRamp`] keeps
/// the same estimates, since the delay depends on the slew at the driver,
/// which the analysis does not know yet. Under the two
/// effective-capacitance models the annotation also holds the pi model of
/// each driven net bit, for the load its driver is read at;
/// [`WireModel::EffectiveCapacitanceRampWire`] holds both, the moments to
/// meet the ramp at the driver and the pi for the load of the fit.
pub(super) fn annotate(
    netlist: &Netlist<'_>,
    graph: &TimingGraph<'_>,
    spef: &Spef,
    wire: Vec<Option<f64>>,
    terminal_cap: impl Fn(Terminal, Transition) -> f64,
    model: WireModel,
) -> Result<Annotation, AnnotationError> {
    let names = Names::of(netlist, &spef.header);
    let vertices: HashMap<Terminal, usize> = graph
        .vertices
        .iter()
        .enumerate()
        .map(|(v, vertex)| (vertex.terminal, v))
        .collect();
    let mut annotation = Annotation {
        caps: wire,
        wire_to: vec![[None; 2]; graph.vertices.len()],
        pi: Default::default(),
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
        // Net bits that assignments join are one wire, whichever of their
        // names the file uses.
        let aliases = netlist.aliases(id);
        let head = aliases[0];
        if !annotated.insert(head) {
            return Err(AnnotationError::DuplicateNet { net: net() });
        }
        if annotation.caps[head.0].is_some() {
            return Err(AnnotationError::WireLoad { net: net() });
        }
        // Count each terminal once across the aliases of the wire.
        let mut load_set = HashSet::new();
        let loads: Vec<_> = netlist
            .wire_loads(id)
            .map(|(_, load)| load)
            .filter(|load| load_set.insert(*load))
            .collect();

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
            if bit.driver != Some(terminal) && !load_set.contains(&terminal) {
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
        let receivers = loads
            .into_iter()
            .map(|load| Ok((load, node(load)?, vertices.get(&load).copied())))
            .collect::<Result<Vec<_>, AnnotationError>>()?;
        annotation.caps[head.0] = Some(block.total_cap_ff());

        let driver = bit.driver.map(node).transpose()?;
        let not_a_tree = |error| AnnotationError::NotATree { net: net(), error };
        let mut pin_caps = Vec::with_capacity(receivers.len());
        for to in EDGES_BY_INDEX {
            pin_caps.clear();
            pin_caps.extend(
                receivers
                    .iter()
                    .map(|&(load, node, _)| (node, terminal_cap(load, to))),
            );
            let (wires, pi): (BTreeMap<_, Wire>, _) = match model {
                WireModel::Elmore
                | WireModel::EffectiveCapacitance
                | WireModel::EffectiveCapacitanceRamp => block.elmore_delays(
                    driver,
                    &pin_caps,
                    names.delimiters,
                    model != WireModel::Elmore,
                    Wire::Elmore,
                ),
                WireModel::TwoMoment => {
                    block.two_moment_delays(driver, &pin_caps, names.delimiters, false, Wire::Step)
                }
                WireModel::TwoMomentRamp => {
                    block.two_moment_delays(driver, &pin_caps, names.delimiters, false, Wire::Ramp)
                }
                WireModel::EffectiveCapacitanceRampWire => {
                    block.two_moment_delays(driver, &pin_caps, names.delimiters, true, Wire::Ramp)
                }
            }
            .map_err(not_a_tree)?;
            if let Some(pi) = pi {
                let models = &mut annotation.pi[to.index()];
                models.resize(netlist.nets.len(), None);
                for alias in aliases {
                    models[alias.0] = Some(pi);
                }
            }
            for &(_, node, vertex) in &receivers {
                if let (Some(&wire), Some(vertex)) = (wires.get(node), vertex) {
                    annotation.wire_to[vertex][to.index()] = Some(wire);
                }
            }
        }
    }
    Ok(annotation)
}

/// The names of a netlist as a SPEF file with one header spells them.
struct Names<'a> {
    delimiters: NameDelimiters,
    /// The hierarchy divider of the file.
    divider: char,
    netlist: &'a Netlist<'a>,
    /// Each net bit by its Verilog spelling.
    nets: HashMap<&'a str, NetId>,
    /// Each instance by name.
    instances: HashMap<&'a str, usize>,
}

impl<'a> Names<'a> {
    fn of(netlist: &'a Netlist<'_>, header: &Header) -> Self {
        Self {
            divider: header.divider,
            // The linked design is flat, even when an instance name contains
            // the SPEF hierarchy divider. The paths of a hierarchical one
            // are matched whole, once their divider is written `/`.
            delimiters: NameDelimiters {
                hierarchy: None,
                ..header.into()
            },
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

    /// `name` with the hierarchy divider of the file written `/`, as the
    /// paths of a hierarchical netlist are; a divider behind a backslash is
    /// part of an identifier and stays.
    fn divided<'n>(&self, name: &'n str) -> Cow<'n, str> {
        if !self.netlist.is_hierarchical() || self.divider == '/' {
            return Cow::Borrowed(name);
        }
        let mut path = String::with_capacity(name.len());
        let mut escaped = false;
        for c in name.chars() {
            path.push(if c == self.divider && !escaped {
                '/'
            } else {
                c
            });
            escaped = c == '\\' && !escaped;
        }
        Cow::Owned(path)
    }

    /// The net bit a net or a port of the file names.
    fn net(&self, name: &str) -> Option<NetId> {
        let name = self.divided(name);
        let (identifier, index) = self.delimiters.bit(&name)?;
        if self.netlist.is_hierarchical() {
            return self.netlist.net_by_path(&identifier, index);
        }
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
                let (instance, pin) = self.delimiters.split_pin(&connection.node)?;
                let instance = self.divided(instance);
                let &instance = self.instances.get(unescaped(&instance)?.as_ref())?;
                // A library names a member of a bus with square brackets.
                let pin = match self.delimiters.bit(pin)? {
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
    /// Two `*D_NET` blocks name one net bit of the design, or two net bits
    /// that assignments join into one wire.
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
    /// The RC network of a block gives no wire delays: it does not form a
    /// valid resistive tree, a load terminal of its net bit would add a
    /// capacitance that is negative or not finite at its node, which is a
    /// [`TreeError::InvalidExtraCap`] naming that node, or a delay derived
    /// from its moments is not finite; under
    /// [`WireModel::EffectiveCapacitance`],
    /// [`WireModel::EffectiveCapacitanceRamp`] and
    /// [`WireModel::EffectiveCapacitanceRampWire`] also when a moment of
    /// the admittance at its driver, or a value of the pi model made of
    /// them, is not finite.
    NotATree {
        /// The name of the block.
        net: String,
        /// What is wrong with the network, or with a capacitance added to it.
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
            // The tree itself may be sound: name what the netlist adds to it.
            Self::NotATree {
                net,
                error: TreeError::InvalidExtraCap { node },
            } => write!(
                f,
                "SPEF net {net:?} cannot be annotated: the pin capacitance or pin load at {node} is negative or not finite"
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
