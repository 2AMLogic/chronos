//! First moment of the RC tree impulse response, after W. C. Elmore,
//! “The Transient Response of Damped Linear Networks with Particular Regard
//! to Wideband Amplifiers”, J. Appl. Phys. 19, 55–63 (1948),
//! doi:10.1063/1.1697872. The tree assembled here also carries the second
//! moment behind [`Net::two_moment_delays_ps`].

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use super::{Connection, ConnectionKind, Direction, Net};

const OHM_FF_TO_PS: f64 = 1e-3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    MissingDriver,
    MultipleDrivers,
    Cycle { from: String, to: String },
    Disconnected { node: String },
    NoLocalCouplingTerminal { from: String, to: String },
    DelayOverflow { node: String },
    MomentOverflow { node: String },
    InvalidExtraCap { node: String },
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
            Self::MomentOverflow { node } => {
                write!(
                    f,
                    "a delay derived from the second moment at {node} is not finite"
                )
            }
            Self::InvalidExtraCap { node } => {
                write!(f, "extra capacitance at {node} is negative or not finite")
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
    /// capacitances enter the first moment.
    pub fn elmore_delays_ps(&self) -> Result<BTreeMap<String, f64>, TreeError> {
        let tree = Tree::build(self, &|_| 0.)?;
        let first = tree.first_moments_ps()?;
        Ok(tree
            .loads()
            .map(|(name, node)| (name.to_owned(), first[node]))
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

/// The resistive tree behind [`Net::elmore_delays_ps`] and
/// [`Net::two_moment_delays_ps`], assembled under their shared rules.
pub(super) struct Tree<'a> {
    net: &'a Net,
    names: Vec<&'a str>,
    ids: HashMap<&'a str, usize>,
    order: Vec<Step>,
    /// Capacitance to ground at each node, in fF.
    cap: Vec<f64>,
    root: usize,
}

impl<'a> Tree<'a> {
    /// Finds the driver, orders the tree and grounds every capacitor. Each
    /// load connection receives what `extra_cap_ff` returns for it, in fF.
    pub(super) fn build(
        net: &'a Net,
        extra_cap_ff: &dyn Fn(&Connection) -> f64,
    ) -> Result<Self, TreeError> {
        let driver = net.driver()?;
        let mut ids = HashMap::new();
        let mut names = Vec::new();
        let mut intern = |name| {
            ids.entry(name).or_insert_with(|| {
                names.push(name);
                names.len() - 1
            });
        };
        for pin in &net.connections {
            intern(pin.node.as_str());
        }
        for res in &net.resistors {
            intern(&res.from);
            intern(&res.to);
        }
        for cap in &net.capacitors {
            if cap.other.is_none() {
                intern(&cap.node);
            }
        }

        let mut edges = vec![Vec::new(); names.len()];
        for (id, res) in net.resistors.iter().enumerate() {
            let from = ids[res.from.as_str()];
            let to = ids[res.to.as_str()];
            edges[from].push((to, res.ohms, id));
            edges[to].push((from, res.ohms, id));
        }
        let root = ids[driver.node.as_str()];
        let order = tree_order(root, &names, &edges)?;
        let mut cap = vec![0.; names.len()];
        for capacitor in &net.capacitors {
            let local = ids.get(capacitor.node.as_str()).copied();
            if let Some(other) = &capacitor.other {
                match (local, ids.get(other.as_str()).copied()) {
                    (Some(a), Some(b)) => {
                        cap[a] += capacitor.cap_ff / 2.;
                        cap[b] += capacitor.cap_ff / 2.;
                    }
                    (Some(i), None) | (None, Some(i)) => cap[i] += capacitor.cap_ff,
                    (None, None) => {
                        return Err(TreeError::NoLocalCouplingTerminal {
                            from: capacitor.node.clone(),
                            to: other.clone(),
                        })
                    }
                }
            } else {
                cap[ids[capacitor.node.as_str()]] += capacitor.cap_ff;
            }
        }
        for pin in net.connections.iter().filter(|pin| pin.node != driver.node) {
            let extra = extra_cap_ff(pin);
            if !(extra.is_finite() && extra >= 0.) {
                return Err(TreeError::InvalidExtraCap {
                    node: pin.node.clone(),
                });
            }
            cap[ids[pin.node.as_str()]] += extra;
        }
        Ok(Self {
            net,
            names,
            ids,
            order,
            cap,
            root,
        })
    }

    #[cfg(test)]
    pub(super) fn names(&self) -> &[&'a str] {
        &self.names
    }

    /// The first moment at every node, in ps.
    pub(super) fn first_moments_ps(&self) -> Result<Vec<f64>, TreeError> {
        let mut downstream = self.cap.clone();
        // Children precede parents on the reverse walk. At the end, the
        // child's subtotal is exactly the capacitance below its incoming edge.
        for step in self.order.iter().skip(1).rev() {
            downstream[step.parent] += downstream[step.node];
        }
        let mut first = vec![0.; self.names.len()];
        for step in self.order.iter().skip(1) {
            let tau = first[step.parent] + (step.ohms * OHM_FF_TO_PS) * downstream[step.node];
            if !tau.is_finite() {
                return Err(TreeError::DelayOverflow {
                    node: self.names[step.node].into(),
                });
            }
            first[step.node] = tau;
        }
        Ok(first)
    }

    /// The second moment at every node, in ps², from the first ones: each
    /// edge contributes its resistance times the downstream capacitance
    /// weighted by the first moment at its node.
    pub(super) fn second_moments_ps2(&self, first_ps: &[f64]) -> Result<Vec<f64>, TreeError> {
        let mut weighted: Vec<f64> = self
            .cap
            .iter()
            .zip(first_ps)
            .map(|(cap, first)| cap * first)
            .collect();
        for step in self.order.iter().skip(1).rev() {
            weighted[step.parent] += weighted[step.node];
        }
        let mut second = vec![0.; self.names.len()];
        for step in self.order.iter().skip(1) {
            let tau = second[step.parent] + (step.ohms * OHM_FF_TO_PS) * weighted[step.node];
            if !tau.is_finite() {
                return Err(TreeError::MomentOverflow {
                    node: self.names[step.node].into(),
                });
            }
            second[step.node] = tau;
        }
        Ok(second)
    }

    /// Each load connection with the id of its node.
    pub(super) fn loads(&self) -> impl Iterator<Item = (&'a str, usize)> + '_ {
        self.net.connections.iter().filter_map(|pin| {
            let id = self.ids[pin.node.as_str()];
            (id != self.root).then_some((pin.node.as_str(), id))
        })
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
