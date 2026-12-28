//! Delay and slew of an RC tree from the first two moments of its impulse
//! response, and the pi model of the admittance it presents at its root.

use std::collections::BTreeMap;

use super::elmore::{Tree, TreeError};
use super::{Connection, NameDelimiters, Net};

const LN_2: f64 = std::f64::consts::LN_2;
const LN_9: f64 = 2.197_224_577_336_219_6;

/// The pi model of the driving-point admittance of an RC tree at its root: a
/// capacitance at the root, a resistance, and a capacitance at the far end
/// of it. It is what a driver at the root sees of the tree, and the load
/// [`crate::sta`](crate::sta) gives the driver's tables under
/// [`WireModel::EffectiveCapacitance`](crate::sta::WireModel::EffectiveCapacitance).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PiModel {
    /// The capacitance in fF at the root.
    pub near_ff: f64,
    /// The resistance in ohms between the two capacitances.
    pub ohms: f64,
    /// The capacitance in fF at the far end of the resistance.
    pub far_ff: f64,
}

impl PiModel {
    /// The capacitance in fF of the whole tree: the near and the far one
    /// together.
    pub fn total_ff(&self) -> f64 {
        self.near_ff + self.far_ff
    }
}

/// Delay and slew of the step response at one load of a resistive tree, in ps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreeDelay {
    /// First moment of the impulse response: the Elmore delay, which is at
    /// least the 50 % delay of the step response.
    pub elmore_ps: f64,
    /// Estimate of the 50 % delay of the step response from two moments.
    pub delay_ps: f64,
    /// Estimate of the 10–90 % transition time of the step response.
    pub slew_ps: f64,
}

impl TreeDelay {
    fn from_moments(node: &str, first_ps: f64, sqrt_second_ps: f64) -> Result<Self, TreeError> {
        let (delay_ps, slew_ps) = if sqrt_second_ps == 0. {
            (0., 0.)
        } else {
            let ratio = first_ps / sqrt_second_ps;
            (
                LN_2 * first_ps * ratio,
                LN_9 * sqrt_second_ps * (2. - ratio * ratio).max(0.).sqrt(),
            )
        };
        if delay_ps.is_finite() && slew_ps.is_finite() {
            Ok(Self {
                elmore_ps: first_ps,
                delay_ps,
                slew_ps,
            })
        } else {
            Err(TreeError::MomentOverflow { node: node.into() })
        }
    }
}

/// The first moment and the square root of the second at every node, both in ps.
pub(super) struct Moments {
    pub(super) first_ps: Vec<f64>,
    pub(super) sqrt_second_ps: Vec<f64>,
}

impl Moments {
    pub(super) fn of(tree: &Tree<'_>) -> Result<Self, TreeError> {
        let first_ps = tree.first_moments_ps()?;
        let sqrt_second_ps = tree.sqrt_second_moments_ps(&first_ps)?;
        Ok(Self {
            first_ps,
            sqrt_second_ps,
        })
    }
}

fn load_delays<T>(
    tree: &Tree<'_>,
    moments: &Moments,
    mut wrap: impl FnMut(TreeDelay) -> T,
) -> Result<BTreeMap<String, T>, TreeError> {
    tree.loads()
        .map(|(name, node)| {
            Ok((
                name.to_owned(),
                wrap(TreeDelay::from_moments(
                    name,
                    moments.first_ps[node],
                    moments.sqrt_second_ps[node],
                )?),
            ))
        })
        .collect()
}

impl Net {
    /// Delay and slew of the step response at each load connection, in ps,
    /// from the first two moments of the impulse response. The driver, the
    /// grounding of coupling capacitors and the errors are those of
    /// [`Net::elmore_delays_ps`]. With zero extra capacitance, `elmore_ps` equals
    /// the value returned by that method.
    ///
    /// `extra_cap_ff` returns the capacitance to add at a load connection, in
    /// fF, typically that of the receiver pin. It is not called for the driver,
    /// whose own capacitance cannot delay another node. The `*L` annotation of
    /// a connection is not read. Every value describes the response to an
    /// ideal step; [`TreeDelay::ramp_response`] gives that to a ramp. [`combine_slews_ps`] combines `slew_ps` with the slew that
    /// reaches the driver.
    ///
    /// # Model
    ///
    /// For a unit step at the driver, the impulse response `h(t)` at a node
    /// integrates to one. Its first two moments are `m1 = ∫ t h dt`, the Elmore
    /// delay, and `m2 = ½ ∫ t² h dt` (R. Gupta, B. Krauter, B. Tutuianu, J. Willis
    /// and L. T. Pileggi, “The Elmore delay as a bound for RC trees with
    /// generalized input signals”, Proc. 32nd Design Automation Conference, 1995,
    /// pp. 364–369, doi:10.1145/217474.217556, eq. 4, also IEEE Trans.
    /// Computer-Aided Design 16(1), 95–104, 1997, doi:10.1109/43.559334). With the
    /// driver an ideal source and the other nodes following `C dv/dt = −G v + g
    /// u`, the transfer function `(G + sC)⁻¹ g`, expanded about `s = 0`, gives
    /// `m1 = G⁻¹ C 1` and `m2 = G⁻¹ C m1`. On a tree, both take two walks in the
    /// order of the Elmore delay. At each node, `m1` sums, over the edges on its path,
    /// the resistance times the capacitance downstream of the edge, and `m2` sums
    /// the resistance times that capacitance weighted by the first moment at its
    /// node.
    ///
    /// The second central moment of `h` is `2 m2 − m1²` (Gupta et al., eq. 19).
    /// Its square root is the standard deviation `σ`.
    ///
    /// - The 50 % delay is `ln 2 · m1² / √m2`, the D2M of C. J. Alpert, A. Devgan
    ///   and C. V. Kashyap, “RC delay metrics for performance optimization”, IEEE
    ///   Trans. Computer-Aided Design 20(5), 571–582, 2001, doi:10.1109/43.920682.
    ///   I.-W. Tseng also gives the equation explicitly on p. 4 of
    ///   [“Between ln 2 and One”](https://doi.org/10.5281/zenodo.24782695).
    /// - The 10–90 % transition time is `ln 9 · σ`. Gupta et al. name `σ` as a
    ///   measure of the transition time. The factor `ln 9` makes the estimate
    ///   exact for a single RC section, whose transition is `ln 9 · RC`.
    ///
    /// Both are exact for a single RC section, where the delay is `ln 2 · RC`.
    /// Gupta et al. also prove that the 50 % delay of the step response lies
    /// between `max(m1 − σ, 0)` and `m1`.
    ///
    /// # Where the estimates are poor
    ///
    /// Two numbers describe the whole response, so both estimates fail where the
    /// response is a fast rise followed by a long tail.
    ///
    /// - **Near the driver.** The first moment of a load there includes most of
    ///   the tree's capacitance, and the estimates inherit its error. At the first
    ///   node of a uniform ladder of 1 kΩ and 10 fF sections the delay was 17 %
    ///   above the simulation with two sections (12.4 ps against 10.6 ps) and 4.1
    ///   times it with sixteen (45.9 ps against 11.2 ps), where the slew was
    ///   1149 ps against 316 ps and the Elmore delay 160 ps. The error falls as
    ///   the load moves away from the driver.
    /// - **A light load beside a heavy one.** Its own response is quick, and the
    ///   tail of the heavy load's response dominates `σ`. In a net of a 200 Ω stub
    ///   and two 900 Ω arms, one ending in 3 fF and the other in 33 fF, the light
    ///   end has 5.2 ps of delay against 4.4 ps simulated and 48 ps of slew
    ///   against 27 ps.
    /// - At the eight other loads of those ladders, a branched tree and the heavy
    ///   arm above, the delay was within 12 % and the slew within 7 %.
    ///
    /// These are the step responses ngspice-47 computed for the nets of
    /// `spef::tests::ngspice_step_responses_stay_within_the_stated_bounds`, which
    /// asserts 25 % for the delay and 80 % for the slew at every load of its first
    /// four nets. Reproduce with `cargo test -p chronos --lib spef::tests::ngspice
    /// -- --nocapture`. Each net is one nominal circuit, without a corner. The
    /// measurements were reproduced on an x86-64 Intel Xeon Platinum 8488C.
    ///
    /// # Errors
    ///
    /// In addition to the errors of [`Net::elmore_delays_ps`], this returns
    /// [`TreeError::InvalidExtraCap`] for a negative or non-finite extra
    /// capacitance and [`TreeError::MomentOverflow`] when a second moment or
    /// a derived estimate exceeds the finite range.
    pub fn two_moment_delays_ps(
        &self,
        extra_cap_ff: impl Fn(&Connection) -> f64,
    ) -> Result<BTreeMap<String, TreeDelay>, TreeError> {
        let tree = Tree::build(self, &extra_cap_ff)?;
        load_delays(&tree, &Moments::of(&tree)?, std::convert::identity)
    }

    /// The two-moment estimates of [`Net::two_moment_delays_ps`] for the tree
    /// rooted at the connection `driver`, whatever direction the file states
    /// for it, with the node naming rules [`Net::elmore_delays`] describes.
    /// `wrap` turns the estimate at a load into the caller's value. With `pi`
    /// set, the second element is the pi model of the driving-point
    /// admittance, from the same tree ([`Net::driving_point_pi`] states the
    /// model); without it none is formed. With no driver, the network is
    /// validated only: there are no delays and no pi.
    pub(crate) fn two_moment_delays<'a, T>(
        &'a self,
        driver: Option<&str>,
        pin_caps_ff: &[(&'a str, f64)],
        delimiters: NameDelimiters,
        pi: bool,
        wrap: impl FnMut(TreeDelay) -> T,
    ) -> Result<(BTreeMap<String, T>, Option<PiModel>), TreeError> {
        let tree = Tree::rooted(self, driver, pin_caps_ff, delimiters)?;
        if driver.is_none() {
            return Ok((BTreeMap::new(), None));
        }
        let moments = Moments::of(&tree)?;
        let delays = load_delays(&tree, &moments, wrap)?;
        let pi = if pi {
            Some(tree.driving_point_pi(&moments.first_ps, &moments.sqrt_second_ps)?)
        } else {
            None
        };
        Ok((delays, pi))
    }

    /// The pi model of the driving-point admittance at the connection
    /// `driver`, in fF and ohms, over the tree [`Net::elmore_delays_from_ps`]
    /// assembles: the same driver rule, the same node naming, the capacitance
    /// of each entry of `pin_caps_ff` at its node, and the couplings grounded
    /// the same way. The capacitance of the driver's own pin is not added.
    ///
    /// # Model
    ///
    /// The admittance the tree presents at its root is `Y(s) = Σ s C_k H_k(s)`
    /// over its capacitors, where `H_k` carries the root to the node of
    /// `C_k`. With the moments of `H_k` that [`Net::two_moment_delays_ps`]
    /// describes, `H_k(s) = 1 − s m1_k + s² m2_k − …`,
    ///
    /// ```text
    /// Y(s) = y1 s − y2 s² + y3 s³ − …,   y1 = Σ C_k,   y2 = Σ C_k m1_k,   y3 = Σ C_k m2_k
    /// ```
    ///
    /// A pi of `C1` at the root, `R`, and `C2` at its far end has
    /// `Y(s) = s C1 + s C2 / (1 + s R C2)`, or `(C1 + C2) s − R C2² s² +
    /// R² C2³ s³ − …`. Matching the three moments gives `C2 = y2² / y3`,
    /// `R = y3² / y2³` and `C1 = y1 − C2` (P. R. O'Brien and T. L. Savarino,
    /// “Modeling the driving-point characteristic of resistive interconnect
    /// for accurate delay estimation”, Proc. IEEE International Conference on
    /// Computer-Aided Design, 1989, pp. 512–515, doi:10.1109/ICCAD.1989.77002).
    /// The match is exact for a tree that is one pi, and for a single RC
    /// section, whose `C1` is zero. Where it makes `C1` negative the third
    /// moment is dropped and the first two are matched with `C1 = 0`: `C2 = y1`
    /// and `R = y2 / y1²`. With no resistance, every capacitance is at the
    /// root: `C1 = y1`, `R = 0` and `C2 = 0`.
    ///
    /// # Errors
    ///
    /// The errors of [`Net::elmore_delays_from_ps`] with `driver` as the
    /// driver, and [`TreeError::MomentOverflow`] when a moment of the
    /// admittance or a positive parameter of the model cannot be represented.
    pub fn driving_point_pi(
        &self,
        driver: &str,
        pin_caps_ff: &[(&str, f64)],
    ) -> Result<PiModel, TreeError> {
        // Not through `Net::elmore_delays`: this caller has no use for the
        // map of load delays.
        let tree = Tree::rooted(self, Some(driver), pin_caps_ff, self.delimiters)?;
        let moments = Moments::of(&tree)?;
        tree.driving_point_pi(&moments.first_ps, &moments.sqrt_second_ps)
    }
}

/// The 10–90 % slew at a load whose driver arrives with the 10–90 % slew
/// `input_slew_ps` and whose step response has the 10–90 % slew
/// `step_slew_ps`: the root of the sum of their squares. The second central
/// moment of an impulse response adds under convolution (Gupta et al., eq. 23
/// and 32), so the `σ` behind both slews adds in quadrature. Both arguments
/// must use the 10–90 % thresholds. For a single RC section the 10–90 %
/// transition is `ln 9 / ln 4` times the 20–80 % one; a 20–80 % slew is not
/// converted here. [`crate::sta::analyze_with_options`] puts the slews of a
/// library on these thresholds before it calls this.
pub fn combine_slews_ps(input_slew_ps: f64, step_slew_ps: f64) -> f64 {
    input_slew_ps.hypot(step_slew_ps)
}
