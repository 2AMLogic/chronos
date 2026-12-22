//! First moment of the RC tree impulse response, after W. C. Elmore,
//! “The Transient Response of Damped Linear Networks with Particular Regard
//! to Wideband Amplifiers”, J. Appl. Phys. 19, 55–63 (1948),
//! doi:10.1063/1.1697872.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use super::{Connection, ConnectionKind, Direction, NameDelimiters, Net};

const OHM_FF_TO_PS: f64 = 1e-3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    MissingDriver,
    MultipleDrivers,
    Cycle { from: String, to: String },
    Disconnected { node: String },
    NoLocalCouplingTerminal { from: String, to: String },
    DelayOverflow { node: String },
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingDriver => write!(f, "no driving connection"),
            Self::MultipleDrivers => write!(f, "ambiguous driving connection"),
            Self::Cycle { from, to } => write!(f, "resistive loop between {from} and {to}"),
            Self::Disconnected { node } => write!(f, "{node} is disconnected from the driver"),
            Self::NoLocalCouplingTerminal { from, to } => write!(
                f,
                "neither terminal of coupling {from} to {to} belongs to this tree"
            ),
            Self::DelayOverflow { node } => {
                write!(f, "Elmore delay at {node} exceeds the finite range")
            }
        }
    }
}

impl std::error::Error for TreeError {}

impl Net {
    /// First-moment delay to each load connection, in ps. An input port or an
    /// output instance pin drives the tree. With no such driver a single
    /// bidirectional connection may drive it. Other bidirectional pins are loads.
    ///
    /// Ground each coupling at 1× its nominal capacitance on the local
    /// terminal. If both terminals belong to this net, divide that one load
    /// equally between them. Membership comes from `*CONN`, `*RES` and grounded
    /// `*CAP` records, independent of coupling terminal order. Only extracted
    /// capacitances enter the first moment: [`Net::elmore_delays_from_ps`]
    /// adds the capacitance of the pins the wire also charges.
    pub fn elmore_delays_ps(&self) -> Result<BTreeMap<String, f64>, TreeError> {
        self.elmore_delays_from_ps(&self.driver()?.node, &[])
    }

    /// First-moment delay in ps to every connection but `driver`, for the
    /// tree rooted at the connection `driver` whatever direction the file
    /// states for it. Each entry of `pin_caps_ff` adds a capacitance in fF at
    /// the node it names, beside the extracted capacitance there: the
    /// capacitance of a pin, which `*CAP` records do not hold. Couplings are
    /// grounded as for [`Net::elmore_delays_ps`]. All node references use the
    /// net’s SPEF delimiters and backslash escapes. An unescaped `*DIVIDER`
    /// separates hierarchy components, while an escaped divider belongs to
    /// the component name. Result keys retain the spellings from `*CONN`.
    ///
    /// # Errors
    ///
    /// Returns a [`TreeError::MissingDriver`] when `driver` is not a
    /// connection of the net, and the other [`TreeError`]s when the resistors
    /// do not form a tree that reaches every node from it. A node only
    /// `pin_caps_ff` names is such a node.
    pub fn elmore_delays_from_ps(
        &self,
        driver: &str,
        pin_caps_ff: &[(&str, f64)],
    ) -> Result<BTreeMap<String, f64>, TreeError> {
        self.elmore_delays(Some(driver), pin_caps_ff, self.delimiters)
    }

    /// Match all RC endpoints with the supplied delimiters and keep connection
    /// spellings in the result. With no driver, validate the network only.
    pub(crate) fn elmore_delays<'a>(
        &'a self,
        driver: Option<&str>,
        pin_caps_ff: &[(&'a str, f64)],
        delimiters: NameDelimiters,
    ) -> Result<BTreeMap<String, f64>, TreeError> {
        let mut ids = HashMap::new();
        let mut names = Vec::new();
        let mut intern = |ids: &mut HashMap<_, _>, name: &'a str| {
            ids.entry(delimiters.rc_node(name)).or_insert_with(|| {
                names.push(name);
                names.len() - 1
            });
        };
        for pin in &self.connections {
            intern(&mut ids, &pin.node);
        }
        // Look up the driver before adding internal nodes: only a connection
        // may drive. For validation alone any node can root a nonempty tree.
        let root = match driver {
            Some(name) => *ids
                .get(&delimiters.rc_node(name))
                .ok_or(TreeError::MissingDriver)?,
            None => 0,
        };
        for res in &self.resistors {
            intern(&mut ids, &res.from);
            intern(&mut ids, &res.to);
        }
        for cap in &self.capacitors {
            if cap.other.is_none() {
                intern(&mut ids, &cap.node);
            }
        }
        for (node, _) in pin_caps_ff {
            intern(&mut ids, node);
        }

        if names.is_empty() {
            return Err(TreeError::MissingDriver);
        }
        let node_id = |name| ids[&delimiters.rc_node(name)];
        let mut edges = vec![Vec::new(); names.len()];
        for (id, res) in self.resistors.iter().enumerate() {
            let from = node_id(&res.from);
            let to = node_id(&res.to);
            edges[from].push((to, res.ohms, id));
            edges[to].push((from, res.ohms, id));
        }

        let order = tree_order(root, &names, &edges)?;
        let mut downstream = vec![0.; names.len()];
        for cap in &self.capacitors {
            if let Some(other) = &cap.other {
                let local = ids.get(&delimiters.rc_node(&cap.node)).copied();
                match (local, ids.get(&delimiters.rc_node(other)).copied()) {
                    (Some(a), Some(b)) => {
                        downstream[a] += cap.cap_ff / 2.;
                        downstream[b] += cap.cap_ff / 2.;
                    }
                    (Some(i), None) | (None, Some(i)) => downstream[i] += cap.cap_ff,
                    (None, None) => {
                        return Err(TreeError::NoLocalCouplingTerminal {
                            from: cap.node.clone(),
                            to: other.clone(),
                        })
                    }
                }
            } else {
                downstream[node_id(&cap.node)] += cap.cap_ff;
            }
        }
        if driver.is_none() {
            return Ok(BTreeMap::new());
        }
        for (node, cap_ff) in pin_caps_ff {
            downstream[node_id(node)] += cap_ff;
        }

        // Children precede parents on the reverse walk. At the end, the
        // child's subtotal is exactly the capacitance below its incoming edge.
        for step in order.iter().skip(1).rev() {
            downstream[step.parent] += downstream[step.node];
        }
        let mut delay = vec![0.; names.len()];
        for step in order.iter().skip(1) {
            let tau = delay[step.parent] + (step.ohms * OHM_FF_TO_PS) * downstream[step.node];
            if !tau.is_finite() {
                return Err(TreeError::DelayOverflow {
                    node: names[step.node].into(),
                });
            }
            delay[step.node] = tau;
        }
        Ok(self
            .connections
            .iter()
            .filter_map(|pin| {
                let id = node_id(&pin.node);
                (id != root).then(|| (pin.node.clone(), delay[id]))
            })
            .collect())
    }

    fn driver(&self) -> Result<&Connection, TreeError> {
        let mut definite = self.connections.iter().filter(|p| {
            matches!(
                (p.kind, p.direction),
                (ConnectionKind::Port, Direction::Input)
                    | (ConnectionKind::InstancePin, Direction::Output)
            )
        });
        if let Some(driver) = definite.next() {
            return if definite.next().is_none() {
                Ok(driver)
            } else {
                Err(TreeError::MultipleDrivers)
            };
        }
        let mut inouts = self
            .connections
            .iter()
            .filter(|p| p.direction == Direction::Inout);
        match (inouts.next(), inouts.next()) {
            (Some(driver), None) => Ok(driver),
            (None, _) => Err(TreeError::MissingDriver),
            _ => Err(TreeError::MultipleDrivers),
        }
    }
}

#[derive(Clone, Copy)]
struct Step {
    node: usize,
    parent: usize,
    ohms: f64,
    edge: Option<usize>,
}

// Visit parents before children without recursion, even for very deep ladders.
// Skip only the incoming resistor by identity so parallel resistors form a loop.
fn tree_order(
    root: usize,
    names: &[&str],
    edges: &[Vec<(usize, f64, usize)>],
) -> Result<Vec<Step>, TreeError> {
    let mut order = vec![Step {
        node: root,
        parent: root,
        ohms: 0.,
        edge: None,
    }];
    let mut visited = vec![false; names.len()];
    visited[root] = true;
    let mut i = 0;
    while let Some(&step) = order.get(i) {
        for &(node, ohms, id) in &edges[step.node] {
            if step.edge == Some(id) {
                continue;
            }
            if visited[node] {
                return Err(TreeError::Cycle {
                    from: names[step.node].into(),
                    to: names[node].into(),
                });
            }
            visited[node] = true;
            order.push(Step {
                node,
                parent: step.node,
                ohms,
                edge: Some(id),
            });
        }
        i += 1;
    }
    if let Some(i) = visited.iter().position(|seen| !seen) {
        return Err(TreeError::Disconnected {
            node: names[i].into(),
        });
    }
    Ok(order)
}
