//! Delay and slew of an RC tree from the first two moments of its impulse
//! response.

use std::collections::BTreeMap;

use super::elmore::{Tree, TreeError};
use super::{Connection, NameDelimiters, Net};

const LN_2: f64 = std::f64::consts::LN_2;
const LN_9: f64 = 2.197_224_577_336_219_6;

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
    /// ideal step. [`combine_slews_ps`] combines `slew_ps` with the slew that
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
        let moments = Moments::of(&tree)?;
        tree.loads()
            .map(|(name, node)| {
                Ok((
                    name.to_owned(),
                    TreeDelay::from_moments(
                        name,
                        moments.first_ps[node],
                        moments.sqrt_second_ps[node],
                    )?,
                ))
            })
            .collect()
    }

    /// The two-moment estimates of [`Net::two_moment_delays_ps`] for the tree
    /// rooted at the connection `driver`, whatever direction the file states
    /// for it, with the node naming rules [`Net::elmore_delays`] describes.
    /// With no driver, the network is validated only.
    pub(crate) fn two_moment_delays<'a>(
        &'a self,
        driver: Option<&str>,
        pin_caps_ff: &[(&'a str, f64)],
        delimiters: NameDelimiters,
    ) -> Result<BTreeMap<String, TreeDelay>, TreeError> {
        let tree = Tree::rooted(self, driver, pin_caps_ff, delimiters)?;
        if driver.is_none() {
            return Ok(BTreeMap::new());
        }
        let moments = Moments::of(&tree)?;
        tree.loads()
            .map(|(name, node)| {
                Ok((
                    name.to_owned(),
                    TreeDelay::from_moments(
                        name,
                        moments.first_ps[node],
                        moments.sqrt_second_ps[node],
                    )?,
                ))
            })
            .collect()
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
