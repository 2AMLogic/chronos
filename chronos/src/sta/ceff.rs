//! The effective capacitance a driver sees behind a resistive net: the load
//! the delay and the transition tables of the driver are read at under
//! [`WireModel::EffectiveCapacitance`](super::WireModel::EffectiveCapacitance).
//!
//! # Model
//!
//! A wire with resistance hides part of its capacitance from its driver: the
//! capacitance beyond the resistance charges through it, so the output of the
//! driver crosses a threshold sooner than it would into the whole net as one
//! lump. The driver is modelled as a voltage source behind a linear
//! resistance `Rd`, a Thévenin equivalent, and its net as the pi model of
//! [`PiModel`], which matches the first three moments of the admittance at
//! the root of the RC tree. This is the approach of J. Qian, S. Pullela and
//! L. Pillage, “Modeling the ‘effective capacitance’ for the RC interconnect
//! of CMOS gates”, IEEE Trans. Computer-Aided Design 13(12), 1526–1535, 1994,
//! doi:10.1109/43.331409, and of F. Dartu, N. Menezes, J. Qian and L. T.
//! Pillage, “A gate-delay model for high-speed CMOS circuits”, Proc. 31st
//! Design Automation Conference, 1994, pp. 576–580, doi:10.1145/196244.196562;
//! the idea goes back to J. K. Ousterhout, “A switch-level timing verifier for
//! digital MOS VLSI”, IEEE Trans. Computer-Aided Design 4(3), 336–349, 1985,
//! doi:10.1109/TCAD.1985.1270130. OpenSTA is used as an external reference
//! only ([`crate::sta`](super)).
//!
//! **The source is a step.** Into one capacitance `C`, the 50 % delay is
//! `Rd C ln 2`. Dividing the delay table’s local load slope in ps/fF by
//! `ln 2` gives the Thévenin resistance `Rd` in kΩ that reproduces it
//! (J. Bhasker and R. Chadha, *Static Timing Analysis for Nanometer Designs: A
//! Practical Approach*, ch. 5 “Delay Calculation”, Springer, 2009,
//! doi:10.1007/978-0-387-93820-2_5). Let `v(t)` be the response at the root of
//! `Rd` and the pi to a unit step. Into a pi of `C1` at the root, `R` and
//! `C2` at its far end it is
//!
//! ```text
//! v(t) = 1 + A e^(−t / τ1) + B e^(−t / τ2)
//! τ1,2 = (b ± √(b² − 4 a)) / 2,   a = Rd R C1 C2,   b = Rd (C1 + C2) + R C2
//! A = (τ1 − R C2) / (τ2 − τ1),    B = (τ2 − R C2) / (τ1 − τ2)
//! ```
//!
//! and `1 − e^(−t / (Rd C))` into one capacitance `C`. The effective
//! capacitance **for the delay** is the lumped capacitance whose response
//! behind `Rd` crosses 50 % when `v` does, `t50 / (Rd ln 2)`. That **for the
//! transition** is the one that takes what `v` takes between the thresholds of
//! the library, `lower` and `upper` of the completed swing:
//! `(t_upper − t_lower) / (Rd ln((1 − lower) / (1 − upper)))`. The delay table
//! is read at the first and the transition table at the second, at the input
//! transition of the arc and for the edge timed. Dartu et al. give the
//! transition its own effective capacitance: the capacitance beyond the
//! resistance stretches the tail of `v`, which the 50 % crossing does not see,
//! so the second can exceed the total capacitance while the first lies below
//! it. A net without resistance is one capacitance, and both are its total.
//!
//! The source switching as a step is the simpler of the published models: the
//! transition the driver would have into a small load is left out, and with
//! it the fact that a slowly switching driver sees more of its net than this
//! estimates. The slews of the driver enter through the tables alone.
//!
//! # Iteration
//!
//! `Rd` is read at the load the driver is taken to see, which is what is
//! being computed, so the effective capacitance is a fixed point. The
//! iteration starts from the total capacitance, reads `Rd` at the current
//! load, and takes the effective capacitance of the response as the next
//! load. It stops when the next load is within [`TOLERANCE`] of the current
//! one, as a fraction of the total, and `Rd` there is within [`TOLERANCE`] of
//! the `Rd` that gave it, relatively: two close loads on two sides of an axis
//! point of the table read different slopes and do not count. It runs at most
//! [`MAX_ROUNDS`] rounds.
//! A table linear in its load has one slope and the iteration ends in its
//! second round. The slope of an interpolated table is piecewise constant in
//! the load, so the step from one load to the next is too: the iteration
//! settles once consecutive loads fall on one side of an axis point, and
//! otherwise jumps between two sides for good. The effective capacitance for
//! the delay is held between zero and the total capacitance.
//!
//! # Failure policy
//!
//! Where the model gives no load the net is timed at its **total
//! capacitance**, as under [`WireModel::Elmore`](super::WireModel::Elmore):
//! when `Rd` is not a positive finite number, a delay table that does not
//! rise with its load or has no load axis; when a crossing or a slope is not
//! finite; and when [`MAX_ROUNDS`] pass without convergence. The analysis
//! states the total capacitance of every net in either case
//! ([`TimingResult::loads`](super::TimingResult::loads)), and nothing tells
//! the two apart.

use crate::spef::PiModel;

const LN_2: f64 = std::f64::consts::LN_2;

/// The most rounds of the iteration behind the effective capacitance.
pub(super) const MAX_ROUNDS: usize = 32;

/// The iteration has converged when two loads in a row are this close, as a
/// fraction of the total capacitance of the net, and their driver resistances
/// are this close, as a fraction of the resistance.
const TOLERANCE: f64 = 1e-6;

/// The loads in fF the delay table and the transition table of a driver are
/// read at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Loads {
    /// The load of the delay table: the effective capacitance for the delay.
    pub delay_ff: f64,
    /// The load of the transition table: the effective capacitance for the
    /// transition.
    pub slew_ff: f64,
}

impl Loads {
    /// Both tables at the total capacitance `total_ff`.
    pub(super) fn lumped(total_ff: f64) -> Self {
        Self {
            delay_ff: total_ff,
            slew_ff: total_ff,
        }
    }
}

/// The loads a driver with the net `pi` behind it is read at, between the
/// thresholds `levels` of the library as fractions of the completed swing:
/// the effective capacitances, with `resistance` the calibrated driver
/// resistance in kΩ at a load in fF, or the total capacitance where the
/// model fails.
pub(super) fn loads(pi: &PiModel, levels: (f64, f64), resistance: impl Fn(f64) -> f64) -> Loads {
    converged(pi, levels, resistance).unwrap_or_else(|| Loads::lumped(pi.total_ff()))
}

fn converged(pi: &PiModel, levels: (f64, f64), resistance: impl Fn(f64) -> f64) -> Option<Loads> {
    let total = pi.total_ff();
    if pi.far_ff == 0.0 || pi.ohms == 0.0 {
        return Some(Loads::lumped(total));
    }
    let mut load = total;
    let mut rd = resistance(load);
    for _ in 0..MAX_ROUNDS {
        if !(rd.is_finite() && rd > 0.0) {
            return None;
        }
        let step = Step::of(rd, pi)?;
        let next = (step.crossing(0.5)? / (rd * LN_2)).clamp(0.0, total);
        // Loads this close can still lie on two sides of an axis point of
        // the table, so the accepted load must select the same resistance.
        let next_rd = if next == load { rd } else { resistance(next) };
        let settled =
            (next - load).abs() <= TOLERANCE * total && (next_rd - rd).abs() <= TOLERANCE * rd;
        if !settled {
            (load, rd) = (next, next_rd);
            continue;
        }
        let (lower, upper) = levels;
        let transition = step.crossing(upper)? - step.crossing(lower)?;
        let slew = transition / (rd * ((1.0 - lower) / (1.0 - upper)).ln());
        return (slew.is_finite() && slew >= 0.0).then_some(Loads {
            delay_ff: next,
            slew_ff: slew,
        });
    }
    None
}

/// The response at the root of a driver `Rd` and of a pi with a resistance
/// and a far capacitance to a unit step, with the resistances in ps per fF
/// and the capacitances in fF. The response is monotone.
enum Step {
    /// Into a capacitance at the far end of a resistance alone, with no
    /// capacitance at the root: the root jumps to `1 − rest` at the step.
    Section { tau: f64, rest: f64 },
    /// Into a pi, as two exponentials.
    Poles {
        slow: f64,
        fast: f64,
        a: f64,
        b: f64,
    },
}

impl Step {
    fn of(rd: f64, pi: &PiModel) -> Option<Self> {
        let r = pi.ohms / 1e3;
        if pi.near_ff == 0.0 {
            let driver = rd + r;
            return Some(Self::Section {
                tau: driver * pi.far_ff,
                rest: rd / driver,
            });
        }
        let (c1, c2) = (pi.near_ff, pi.far_ff);
        let a = rd * r * c1 * c2;
        let b = rd * (c1 + c2) + r * c2;
        let slow = 0.5 * (b + (b * b - 4.0 * a).max(0.0).sqrt());
        let fast = a / slow;
        let (near, far) = (slow - r * c2, fast - r * c2);
        let step = Self::Poles {
            slow,
            fast,
            a: near / (fast - slow),
            b: far / (slow - fast),
        };
        [slow, fast, near, far]
            .iter()
            .all(|value| value.is_finite())
            .then_some(step)
    }

    fn at(&self, t: f64) -> f64 {
        match *self {
            Self::Section { tau, rest } => 1.0 - rest * (-t / tau).exp(),
            Self::Poles { slow, fast, a, b } => 1.0 + a * (-t / slow).exp() + b * (-t / fast).exp(),
        }
    }

    /// The first time the response reaches `level` of the swing, or `None`
    /// when that is not a finite time.
    fn crossing(&self, level: f64) -> Option<f64> {
        let reached = 1.0 - level;
        if let Self::Section { tau, rest } = *self {
            return Some(if rest <= reached {
                0.0
            } else {
                tau * (rest / reached).ln()
            });
        }
        // The response is monotone and tends to one: bracket the crossing
        // from the slow time constant, then bisect it to the last bit.
        let Self::Poles { slow, .. } = *self else {
            return None;
        };
        let (mut low, mut high) = (0.0, slow);
        for _ in 0..1100 {
            if !high.is_finite() {
                return None;
            }
            if self.at(high) >= level {
                break;
            }
            high *= 2.0;
        }
        if !high.is_finite() || self.at(high) < level {
            return None;
        }
        for _ in 0..200 {
            let mid = 0.5 * (low + high);
            if mid == low || mid == high {
                break;
            }
            if self.at(mid) < level {
                low = mid;
            } else {
                high = mid;
            }
        }
        Some(0.5 * (low + high))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The thresholds of the fixture library, between 20 % and 80 % of the
    /// completed swing.
    const LEVELS: (f64, f64) = (0.2, 0.8);

    #[track_caller]
    fn near(actual: f64, expected: f64, tolerance: f64, what: &str) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{what}: {actual} is not {expected}"
        );
    }

    /// The loads of the pi `c1`, `ohms`, `c2` behind a constant `rd` in kΩ.
    fn behind(rd: f64, c1: f64, ohms: f64, c2: f64) -> Loads {
        loads(
            &PiModel {
                near_ff: c1,
                ohms,
                far_ff: c2,
            },
            LEVELS,
            |_| rd,
        )
    }

    /// The step response of the same circuit from the state-space form of
    /// the two node equations, solved as a second-order equation in `v0`
    /// with its initial slope: a route independent of the partial fractions
    /// of [`Step`]. Returns the time the response first reaches `level`.
    fn reference(rd: f64, c1: f64, ohms: f64, c2: f64, level: f64) -> f64 {
        let r = ohms / 1e3;
        // C1 v0' = (1 − v0) / Rd + (v1 − v0) / R and C2 v1' = (v0 − v1) / R.
        let a = rd * r * c1 * c2;
        let b = rd * (c1 + c2) + r * c2;
        let root = (b * b - 4.0 * a).sqrt();
        let (p1, p2) = ((-b + root) / (2.0 * a), (-b - root) / (2.0 * a));
        // v0(0) = 0 and v0'(0) = 1 / (Rd C1).
        let slope = 1.0 / (rd * c1);
        let k1 = (slope - p2 * (0.0 - 1.0)) / (p1 - p2);
        let k2 = 0.0 - 1.0 - k1;
        let v = |t: f64| 1.0 + k1 * (p1 * t).exp() + k2 * (p2 * t).exp();
        let (mut lo, mut hi) = (0.0, 1.0);
        while v(hi) < level {
            hi *= 2.0;
        }
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if v(mid) < level {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }

    #[test]
    fn a_linear_driver_into_one_pi_load_matches_the_closed_form() {
        // Rd = 0.8 kΩ into 1 fF, 1 kΩ and 4 fF: the root crosses 20 % at
        // 0.197949 ps, 50 % at 0.917079 ps and 80 % at 6.943386 ps, so the
        // effective capacitance is 1.65383151 fF for the delay and
        // 6.08225518 fF for the transition, within 1e-9 fF.
        let loads = behind(0.8, 1.0, 1000.0, 4.0);
        near(loads.delay_ff, 1.653_831_510_5, 1e-9, "the delay");
        near(loads.slew_ff, 6.082_255_176_2, 1e-9, "the transition");
        let t = |level| reference(0.8, 1.0, 1000.0, 4.0, level);
        near(
            loads.delay_ff,
            t(0.5) / (0.8 * LN_2),
            1e-9,
            "the state-space form",
        );
        near(
            loads.slew_ff,
            (t(0.8) - t(0.2)) / (0.8 * 4.0_f64.ln()),
            1e-9,
            "the state-space form",
        );

        // Rd = 0.5 kΩ into 2 fF, 1 kΩ and 6 fF: 2.60714261 fF and
        // 8.51322853 fF, the latter above the 8 fF of the net.
        let loads = behind(0.5, 2.0, 1000.0, 6.0);
        near(loads.delay_ff, 2.607_142_613_8, 1e-9, "the delay");
        near(loads.slew_ff, 8.513_228_532_5, 1e-9, "the transition");

        // Rd = 1 kΩ into 3 fF, 1 kΩ and 3 fF: 4.58618484 fF and
        // 6.74098820 fF.
        let loads = behind(1.0, 3.0, 1000.0, 3.0);
        near(loads.delay_ff, 4.586_184_843_6, 1e-9, "the delay");
        near(loads.slew_ff, 6.740_988_200_7, 1e-9, "the transition");
        let t = |level| reference(1.0, 3.0, 1000.0, 3.0, level);
        near(loads.delay_ff, t(0.5) / LN_2, 1e-9, "the state-space form");
    }

    #[test]
    fn the_transition_is_taken_between_the_thresholds_asked_for() {
        // The same circuit between 10 % and 90 %: a longer transition, so a
        // larger effective capacitance for it, while the delay keeps its own.
        let pi = PiModel {
            near_ff: 1.0,
            ohms: 1000.0,
            far_ff: 4.0,
        };
        let loads = loads(&pi, (0.1, 0.9), |_| 0.8);
        let t = |level| reference(0.8, 1.0, 1000.0, 4.0, level);
        near(loads.delay_ff, 1.653_831_510_5, 1e-9, "the delay");
        near(
            loads.slew_ff,
            (t(0.9) - t(0.1)) / (0.8 * 9.0_f64.ln()),
            1e-9,
            "the transition",
        );
        assert!(loads.slew_ff > 6.082_255_176_2);
    }

    #[test]
    fn a_section_without_a_root_capacitance_crosses_as_its_divider_does() {
        // Rd = 0.8 kΩ, no capacitance at the root, 0.5 kΩ and 5 fF at the far
        // end. The root jumps to 0.5 / 1.3 = 38 % of the swing at the step,
        // then rises with the time constant 1.3 kΩ · 5 fF = 6.5 ps: it
        // crosses 20 % at once, 50 % after 6.5 · ln(0.6154 / 0.5) =
        // 1.349656 ps and 80 % after 6.5 · ln(0.6154 / 0.2) = 7.305546 ps.
        // So 2.43392729 fF for the delay and 6.58729653 fF for the
        // transition, within 1e-9 fF.
        let loads = behind(0.8, 0.0, 500.0, 5.0);
        near(loads.delay_ff, 2.433_927_290_1, 1e-9, "the delay");
        near(loads.slew_ff, 6.587_296_530_5, 1e-9, "the transition");
        // With a driver resistance no greater than the wire resistance, the jump clears 50 %.
        let loads = behind(0.5, 0.0, 500.0, 5.0);
        assert_eq!(loads.delay_ff, 0.0);
    }

    #[test]
    fn a_net_without_resistance_or_far_capacitance_is_its_total() {
        use std::cell::Cell;
        for pi in [
            PiModel {
                near_ff: 7.5,
                ohms: 0.0,
                far_ff: 0.0,
            },
            PiModel {
                near_ff: 3.0,
                ohms: 0.0,
                far_ff: 4.5,
            },
            PiModel {
                near_ff: 7.5,
                ohms: 1000.0,
                far_ff: 0.0,
            },
        ] {
            // The tables are not read: there is nothing to iterate.
            let reads = Cell::new(0);
            let loads = loads(&pi, LEVELS, |_| {
                reads.set(reads.get() + 1);
                0.6
            });
            assert_eq!(loads, Loads::lumped(7.5), "{pi:?}");
            assert_eq!(reads.get(), 0, "{pi:?}");
        }
    }

    #[test]
    fn a_table_linear_in_its_load_ends_the_iteration_in_its_second_round() {
        use std::cell::Cell;
        let pi = PiModel {
            near_ff: 1.0,
            ohms: 1000.0,
            far_ff: 4.0,
        };
        let reads = Cell::new(0);
        let loads = loads(&pi, LEVELS, |_| {
            reads.set(reads.get() + 1);
            0.8
        });
        assert_eq!(reads.get(), 2);
        // Read at the total, 5 fF, then at the effective capacitance of the
        // response to that read, 1.6538 fF, where the same slope gives the
        // same answer.
        let expected = behind(0.8, 1.0, 1000.0, 4.0);
        near(loads.delay_ff, expected.delay_ff, 1e-9, "the delay");
        near(loads.slew_ff, expected.slew_ff, 1e-9, "the transition");
    }

    #[test]
    fn a_table_whose_slope_jumps_with_the_load_is_followed_to_its_fixed_point() {
        // Above 3 fF the driver resistance is 0.2 kΩ and the step sees
        // less than 3 fF. Below 3 fF the resistance is 2 kΩ and the step
        // sees more than 3 fF, so successive reads alternate forever.
        let pi = PiModel {
            near_ff: 1.0,
            ohms: 1000.0,
            far_ff: 4.0,
        };
        let low_rd_load = behind(0.2, 1.0, 1000.0, 4.0).delay_ff;
        let high_rd_load = behind(2.0, 1.0, 1000.0, 4.0).delay_ff;
        assert!(
            low_rd_load < 3.0 && high_rd_load > 3.0,
            "{low_rd_load} and {high_rd_load}"
        );
        assert_eq!(
            loads(&pi, LEVELS, |at| if at > 3.0 { 0.2 } else { 2.0 }),
            Loads::lumped(5.0),
            "the iteration does not converge and the net is timed at its total"
        );
        // A kink that does hold a fixed point is followed: below 3 fF the
        // driver resistance is 0.8 kΩ, which sees 1.6538 fF, below 3 fF.
        let loads = loads(&pi, LEVELS, |at| if at > 3.0 { 0.2 } else { 0.8 });
        assert_eq!(loads, behind(0.8, 1.0, 1000.0, 4.0));
    }

    #[test]
    fn a_driver_without_a_sensible_resistance_is_timed_at_the_total() {
        let pi = PiModel {
            near_ff: 1.0,
            ohms: 1000.0,
            far_ff: 4.0,
        };
        for rd in [0.0, -0.6, f64::NAN, f64::INFINITY, 1e200] {
            let loads = loads(&pi, LEVELS, |_| rd);
            assert_eq!(loads, Loads::lumped(5.0), "Rd = {rd}");
        }
    }
}
