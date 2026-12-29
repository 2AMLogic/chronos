//! First moment of the RC tree impulse response, after W. C. Elmore,
//! “The Transient Response of Damped Linear Networks with Particular Regard
//! to Wideband Amplifiers”, J. Appl. Phys. 19, 55–63 (1948),
//! doi:10.1063/1.1697872. The tree assembled here also carries the second
//! moment behind [`Net::two_moment_delays_ps`], and gives the moments of
//! the admittance its root presents behind [`Net::driving_point_pi`].

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use super::moments::PiModel;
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
    /// `pin_caps_ff` names is such a node. An entry of `pin_caps_ff` that is
    /// negative or not finite is a [`TreeError::InvalidExtraCap`] naming its
    /// node as the entry spells it: each entry is checked by itself, whatever
    /// else lies at that node.
    pub fn elmore_delays_from_ps(
        &self,
        driver: &str,
        pin_caps_ff: &[(&str, f64)],
    ) -> Result<BTreeMap<String, f64>, TreeError> {
        self.elmore_delays(
            Some(driver),
            pin_caps_ff,
            self.delimiters,
            false,
            std::convert::identity,
        )
        .map(|(delays, _)| delays)
    }

    /// Match all RC endpoints with the supplied delimiters and keep connection
    /// spellings in the result. `wrap` turns the delay at a load, in ps, into
    /// the caller's value. With `pi` set, the second element is the pi model
    /// of the driving-point admittance, from the same first moments
    /// ([`Net::driving_point_pi`] states the model); without it no second
    /// moment is formed. With no driver, validate the network only: there
    /// are no delays and no pi.
    pub(crate) fn elmore_delays<'a, T>(
        &'a self,
        driver: Option<&str>,
        pin_caps_ff: &[(&'a str, f64)],
        delimiters: NameDelimiters,
        pi: bool,
        mut wrap: impl FnMut(f64) -> T,
    ) -> Result<(BTreeMap<String, T>, Option<PiModel>), TreeError> {
        let tree = Tree::rooted(self, driver, pin_caps_ff, delimiters)?;
        if driver.is_none() {
            return Ok((BTreeMap::new(), None));
        }
        let first = tree.first_moments_ps()?;
        let delays = tree
            .loads()
            .map(|(name, node)| (name.to_owned(), wrap(first[node])))
            .collect();
        let pi = if pi {
            let sqrt_second = tree.sqrt_second_moments_ps(&first)?;
            Some(tree.driving_point_pi(&first, &sqrt_second)?)
        } else {
            None
        };
        Ok((delays, pi))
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
    names: Vec<&'a str>,
    loads: Vec<(&'a Connection, usize)>,
    order: Vec<Step>,
    /// Capacitance to ground at each node, in fF.
    cap: Vec<f64>,
}

impl<'a> Tree<'a> {
    /// Finds the driver, orders the tree and grounds every capacitor. Each
    /// load connection receives what `extra_cap_ff` returns for it, in fF.
    pub(super) fn build(
        net: &'a Net,
        extra_cap_ff: &dyn Fn(&Connection) -> f64,
    ) -> Result<Self, TreeError> {
        let driver = &net.driver()?.node;
        let mut tree = Self::rooted(net, Some(driver), &[], net.delimiters)?;
        for &(pin, id) in &tree.loads {
            tree.cap[id] += extra_cap(&pin.node, extra_cap_ff(pin))?;
        }
        Ok(tree)
    }

    /// Assemble the RC tree using the caller's node naming rules. An
    /// undriven net still needs a connected, acyclic resistor network.
    pub(super) fn rooted(
        net: &'a Net,
        driver: Option<&str>,
        pin_caps_ff: &[(&'a str, f64)],
        delimiters: NameDelimiters,
    ) -> Result<Self, TreeError> {
        let mut ids = HashMap::new();
        let mut names = Vec::new();
        let mut intern = |ids: &mut HashMap<_, _>, name: &'a str| {
            *ids.entry(delimiters.rc_node(name)).or_insert_with(|| {
                names.push(name);
                names.len() - 1
            })
        };
        let mut loads: Vec<_> = net
            .connections
            .iter()
            .map(|pin| (pin, intern(&mut ids, &pin.node)))
            .collect();
        // Look up the driver before adding internal nodes: only a connection
        // may drive. For validation alone any node can root a nonempty tree.
        let root = match driver {
            Some(name) => *ids
                .get(&delimiters.rc_node(name))
                .ok_or(TreeError::MissingDriver)?,
            None => 0,
        };
        loads.retain(|&(_, id)| id != root);
        for res in &net.resistors {
            intern(&mut ids, &res.from);
            intern(&mut ids, &res.to);
        }
        for cap in &net.capacitors {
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
        for (id, res) in net.resistors.iter().enumerate() {
            let from = node_id(&res.from);
            let to = node_id(&res.to);
            edges[from].push((to, res.ohms, id));
            edges[to].push((from, res.ohms, id));
        }

        let order = tree_order(root, &names, &edges)?;
        let mut cap_at_node = vec![0.; names.len()];
        for cap in &net.capacitors {
            if let Some(other) = &cap.other {
                let local = ids.get(&delimiters.rc_node(&cap.node)).copied();
                match (local, ids.get(&delimiters.rc_node(other)).copied()) {
                    (Some(a), Some(b)) => {
                        cap_at_node[a] += cap.cap_ff / 2.;
                        cap_at_node[b] += cap.cap_ff / 2.;
                    }
                    (Some(i), None) | (None, Some(i)) => cap_at_node[i] += cap.cap_ff,
                    (None, None) => {
                        return Err(TreeError::NoLocalCouplingTerminal {
                            from: cap.node.clone(),
                            to: other.clone(),
                        })
                    }
                }
            } else {
                cap_at_node[node_id(&cap.node)] += cap.cap_ff;
            }
        }
        for &(node, cap_ff) in pin_caps_ff {
            cap_at_node[node_id(node)] += extra_cap(node, cap_ff)?;
        }

        Ok(Self {
            names,
            loads,
            order,
            cap: cap_at_node,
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
            let cap = downstream[step.node];
            // Keep the resistance conversion from rounding a small edge to zero.
            let edge_ps = if step.ohms < f64::MIN_POSITIVE / OHM_FF_TO_PS {
                step.ohms * (cap * OHM_FF_TO_PS)
            } else {
                (step.ohms * OHM_FF_TO_PS) * cap
            };
            let tau = first[step.parent] + edge_ps;
            if !tau.is_finite() {
                return Err(TreeError::DelayOverflow {
                    node: self.names[step.node].into(),
                });
            }
            first[step.node] = tau;
        }
        Ok(first)
    }

    /// Square root of the second moment at each node, in ps. Carry both
    /// downstream weights and moments as square roots: hypot adds their
    /// squares without forming C × m1, which can underflow or overflow
    /// before multiplication by the edge resistance brings it back in range.
    pub(super) fn sqrt_second_moments_ps(&self, first_ps: &[f64]) -> Result<Vec<f64>, TreeError> {
        let mut sqrt_weight: Vec<f64> = self
            .cap
            .iter()
            .zip(first_ps)
            .map(|(cap, first)| cap.sqrt() * first.sqrt())
            .collect();
        for step in self.order.iter().skip(1).rev() {
            sqrt_weight[step.parent] = sqrt_weight[step.parent].hypot(sqrt_weight[step.node]);
        }
        let mut roots = vec![0_f64; self.names.len()];
        for step in self.order.iter().skip(1) {
            let edge = (step.ohms.sqrt() * OHM_FF_TO_PS.sqrt()) * sqrt_weight[step.node];
            let root = roots[step.parent].hypot(edge);
            if !(root * root).is_finite() {
                return Err(TreeError::MomentOverflow {
                    node: self.names[step.node].into(),
                });
            }
            roots[step.node] = root;
        }
        Ok(roots)
    }

    /// Each load connection with the id of its node.
    pub(super) fn loads(&self) -> impl Iterator<Item = (&'a str, usize)> + '_ {
        self.loads.iter().map(|&(pin, id)| (pin.node.as_str(), id))
    }

    /// The pi model of the driving-point admittance at the root, from the
    /// first moment at every node and the second moment it gives
    /// ([`Net::driving_point_pi`] states the model).
    pub(super) fn driving_point_pi(
        &self,
        first_ps: &[f64],
        sqrt_second: &[f64],
    ) -> Result<PiModel, TreeError> {
        let overflow = || TreeError::MomentOverflow {
            node: self.names[self.order[0].node].into(),
        };
        let total: f64 = self.cap.iter().sum();
        if !total.is_finite() {
            return Err(overflow());
        }
        // Measure time in units of the largest moment time in ps. For a
        // single RC section both normalized moments at its far end are 1,
        // even when multiplying its capacitance by its delay would overflow.
        let time = first_ps
            .iter()
            .chain(sqrt_second)
            .copied()
            .fold(0.0, f64::max);
        if time == 0.0 {
            return Ok(PiModel {
                near_ff: total,
                ohms: 0.0,
                far_ff: 0.0,
            });
        }
        let (mut second, mut third) = (0.0, 0.0);
        for ((&cap, m1), sqrt_m2) in self.cap.iter().zip(first_ps).zip(sqrt_second) {
            second += cap * (m1 / time);
            let root = sqrt_m2 / time;
            third += cap * root * root;
        }
        // First fit the time constant y3/y2, then Cfar = y2 / (R Cfar).
        // Clamp Cfar to the total and recover R from y2 = R Cfar² in
        // either case, without forming powers of the moments.
        if second <= 0.0 || third <= 0.0 {
            return Err(overflow());
        }
        let far = (second / (third / second)).min(total);
        let ohms = (second / far) * (time * 1e3) / far;
        if !(ohms.is_finite() && ohms > 0.0) {
            return Err(overflow());
        }
        Ok(PiModel {
            near_ff: total - far,
            ohms,
            far_ff: far,
        })
    }
}

/// `cap_ff` when a caller may add it at `node` beside the extracted
/// capacitance: a finite capacitance that is not negative. A negative one
/// would let a load switch before its driver.
fn extra_cap(node: &str, cap_ff: f64) -> Result<f64, TreeError> {
    if cap_ff.is_finite() && cap_ff >= 0. {
        Ok(cap_ff)
    } else {
        Err(TreeError::InvalidExtraCap { node: node.into() })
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
