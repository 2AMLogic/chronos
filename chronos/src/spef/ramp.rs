//! The two-moment response of a wire to a saturated ramp at its driver.
//!
//! # Model
//!
//! The driver rises linearly over its full swing in the time `T` and then
//! holds; a falling edge is the mirror image. Two moments do not determine the
//! response, so the model takes its shape from the one network it must be
//! exact for, a single RC section, and its two ends from the estimates of the
//! step response ([`TreeDelay`]).
//!
//! **The section.** Let `τ = σ`, the standard deviation of the impulse
//! response, so that `ln 9 · τ` is the step slew of [`TreeDelay`]. With times
//! in units of `τ`, `x = T / τ` and `u = t / τ`, the ramp `min(u / x, 1)`
//! drives the section `v' + v = min(u / x, 1)` from rest, and
//!
//! ```text
//! v(u) = (u − 1 + e^(−u)) / x              for u ≤ x
//! v(u) = 1 − (e^x − 1) e^(−u) / x          for u ≥ x
//! ```
//!
//! The ramp crosses the level `p` at `u = p x`. The response crosses it later
//! by the lag `L(p, x)`. While the ramp still rises, that is when
//! `p ≤ v(x) = 1 − (1 − e^(−x)) / x`, `L` is the root of
//! `L = 1 − e^(−(p x + L))`. After it,
//!
//! ```text
//! L = (1 − p) x + ln((1 − e^(−x)) / x) − ln(1 − p)
//! ```
//!
//! `L(p, 0) = −ln(1 − p)`, the step response, and `L(p, x) → 1` as `x` grows:
//! a slow ramp is followed `τ` later.
//!
//! **Transition.** The time between the levels `p` and `q` of the swing is
//! `(q − p) T + τ (L(q, x) − L(p, x))`, that of the section. It is
//! `τ ln((1 − p) / (1 − q))` for a step and tends to `(q − p) T`, the
//! transition of the driver, for a slow ramp.
//!
//! **Delay.** A tree is not one section: the 50 % delay of its step response
//! is the two-moment estimate `D` and not `ln 2 · τ`, and behind a slow ramp
//! every load follows its driver by its Elmore delay `m1`, the first moment of
//! `h`, and not by `σ`. The delay, from the 50 % crossing of the ramp to that
//! of the load, therefore goes from `D` to `m1` as that of the section goes
//! from `ln 2 · τ` to `τ`:
//!
//! ```text
//! delay = D + w (m1 − D),    w = (L(1/2, x) − ln 2) / (1 − ln 2)
//! ```
//!
//! `w` rises from 0 to 1. For a single section `D = ln 2 · τ` and `m1 = τ`,
//! and the delay is `τ L(1/2, x)`, the exact one.
//!
//! Extending a step metric to a ramp by interpolating between it and the
//! Elmore delay is the approach of PERI (C. V. Kashyap, C. J. Alpert, F. Liu
//! and A. Devgan, “Closed-form expressions for extending step delay and slew
//! metrics to ramp inputs”, Proc. International Symposium on Physical Design,
//! 2003). The weight `w` above is not taken from that paper: it is the exact
//! one of a single section.

use super::TreeDelay;

const LN_2: f64 = std::f64::consts::LN_2;
const LN_9: f64 = 2.197_224_577_336_219_6;

/// Delay and transition at one load of a resistive tree whose driver switches
/// as a saturated ramp, in ps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RampResponse {
    /// Estimate of the time from the 50 % crossing at the driver to that at
    /// the load.
    pub delay_ps: f64,
    /// Estimate of the time the load takes between the two levels asked for.
    pub transition_ps: f64,
}

impl TreeDelay {
    /// Delay and transition at the load when the driver is a saturated ramp
    /// that takes `ramp_ps` over its **full** swing. `lower` and `upper` are
    /// the levels the transition is measured between, as fractions of the
    /// swing completed: `0.2` and `0.8` for the 20–80 % slew of either edge.
    ///
    /// A linear edge whose transition between those levels is `s` has the full
    /// transition `s / (upper − lower)`.
    ///
    /// A ramp of zero length gives [`TreeDelay::delay_ps`] and the transition
    /// `ln((1 − lower) / (1 − upper)) / ln 9` times [`TreeDelay::slew_ps`],
    /// which is `slew_ps` itself between 10 and 90 %. A very slow ramp gives a
    /// delay that tends to [`TreeDelay::elmore_ps`] and the transition of the
    /// driver. Both are exact for a single RC section at every ramp.
    ///
    /// `None` when `ramp_ps` is negative or not finite, or unless
    /// `0 < lower < upper < 1`.
    ///
    /// # Model
    ///
    /// With `τ = slew_ps / ln 9` and `x = ramp_ps / τ`, let `τ L(p, x)` be the
    /// time by which the response of a single RC section of time constant `τ`
    /// crosses the level `p` after the ramp does: `L = 1 − e^(−(p x + L))`
    /// while the ramp still rises, that is for `p ≤ 1 − (1 − e^(−x)) / x`, and
    /// `L = (1 − p) x + ln((1 − e^(−x)) / x) − ln(1 − p)` after it. The
    /// transition is that of the section, `(upper − lower) ramp_ps +
    /// τ (L(upper, x) − L(lower, x))`. The delay goes from the step estimate
    /// to the Elmore delay as that of the section does, `delay_ps +
    /// w (elmore_ps − delay_ps)` with `w = (L(1/2, x) − ln 2) / (1 − ln 2)`.
    ///
    /// Interpolating between a step metric and the Elmore delay is the approach
    /// of PERI (C. V. Kashyap, C. J. Alpert, F. Liu and A. Devgan, “Closed-form
    /// expressions for extending step delay and slew metrics to ramp inputs”,
    /// Proc. International Symposium on Physical Design, 2003). The weight `w`
    /// is not taken from that paper: it is the exact one of a single section.
    pub fn ramp_response(&self, ramp_ps: f64, lower: f64, upper: f64) -> Option<RampResponse> {
        (ramp_ps.is_finite() && ramp_ps >= 0. && 0. < lower && lower < upper && upper < 1.)
            .then(|| self.behind_ramp(ramp_ps, lower, upper))
    }

    /// [`TreeDelay::ramp_response`] for arguments already known to be valid.
    pub(crate) fn behind_ramp(&self, ramp_ps: f64, lower: f64, upper: f64) -> RampResponse {
        let tau = self.slew_ps / LN_9;
        let x = if ramp_ps == 0. { 0. } else { ramp_ps / tau };
        let weight = ((lag(0.5, x) - LN_2) / (1. - LN_2)).clamp(0., 1.);
        RampResponse {
            delay_ps: self.delay_ps + weight * (self.elmore_ps - self.delay_ps),
            transition_ps: (upper - lower) * ramp_ps + tau * (lag(upper, x) - lag(lower, x)),
        }
    }
}

/// `L(level, x)` of the module documentation: how long after a ramp of `x`
/// time constants the response of one RC section crosses `level`, in time
/// constants.
fn lag(level: f64, x: f64) -> f64 {
    if x == 0. {
        return -(-level).ln_1p();
    }
    if !x.is_finite() {
        return 1.;
    }
    // The fraction of the swing the section has made up when the ramp ends.
    if level > 1. + (-x).exp_m1() / x {
        return (1. - level) * x + (-(-x).exp_m1() / x).ln() - (-level).ln_1p();
    }
    // Newton's method on the convex `L − 1 + e^(−(level x + L))`, from the
    // right of its root: it descends until rounding stops it.
    let mut lag = 1.;
    for _ in 0..100 {
        let rest = (-(level * x + lag)).exp_m1();
        let next = lag + (lag + rest) / rest;
        if next < lag {
            lag = next;
        } else {
            break;
        }
    }
    lag
}
