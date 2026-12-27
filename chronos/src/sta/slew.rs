//! Slews between the thresholds of a library and the 10–90 % thresholds of
//! the step response of a wire, which [`analyze_with_options`](super)
//! combines under the two-moment wire model, and between those thresholds and
//! the ramp of the whole swing, which drives a wire under the ramp model.

use super::{StaError, Transition};
use crate::liberty::SlewThresholds;

const LN_9: f64 = 2.197_224_577_336_219_6;

/// Puts the slew of a rising and of a falling edge on the 10–90 %
/// thresholds, and back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SlewScale {
    /// The 10–90 % transition of an edge as a multiple of its transition
    /// between the thresholds of the library, by [`Transition::index`].
    ratio: [f64; 2],
    /// The thresholds of the library as fractions of the swing an edge has
    /// completed, the earlier first, by [`Transition::index`].
    levels: [(f64, f64); 2],
    /// `slew_derate_from_library`.
    derate: f64,
}

impl SlewScale {
    /// The scale of the thresholds `thresholds`.
    ///
    /// # Errors
    ///
    /// Returns a [`StaError::SlewThresholds`] when a threshold is not a
    /// finite percentage strictly between 0 and 100, when the two thresholds
    /// of an edge are equal, or when the derate is not finite and positive:
    /// the reader of a library refuses these, but options are built by hand
    /// too.
    pub(super) fn new(thresholds: &SlewThresholds) -> Result<Self, StaError> {
        for (name, value) in [
            ("slew_lower_threshold_pct_rise", thresholds.lower_rise),
            ("slew_upper_threshold_pct_rise", thresholds.upper_rise),
            ("slew_lower_threshold_pct_fall", thresholds.lower_fall),
            ("slew_upper_threshold_pct_fall", thresholds.upper_fall),
        ] {
            if !value.is_finite() || value <= 0.0 || value >= 100.0 {
                return Err(StaError::SlewThresholds {
                    what: format!("{name} of the analysis options is {value}"),
                });
            }
        }
        for (edge, (lower, upper)) in [
            (
                Transition::Rise,
                (thresholds.lower_rise, thresholds.upper_rise),
            ),
            (
                Transition::Fall,
                (thresholds.lower_fall, thresholds.upper_fall),
            ),
        ] {
            if lower == upper {
                return Err(StaError::SlewThresholds {
                    what: format!(
                        "the two slew thresholds of a {edge} edge of the analysis options are both {lower}"
                    ),
                });
            }
        }
        if !thresholds.derate.is_finite() || thresholds.derate <= 0.0 {
            return Err(StaError::SlewThresholds {
                what: format!(
                    "slew_derate_from_library of the analysis options is {}",
                    thresholds.derate
                ),
            });
        }
        // A falling edge has completed `1 − v` of its swing at the level `v`.
        let ordered = |a: f64, b: f64| (a.min(b) / 100.0, a.max(b) / 100.0);
        Ok(Self {
            levels: [
                ordered(thresholds.lower_rise, thresholds.upper_rise),
                ordered(100.0 - thresholds.lower_fall, 100.0 - thresholds.upper_fall),
            ],
            derate: thresholds.derate,
            ratio: [
                ratio(
                    thresholds.lower_rise,
                    thresholds.upper_rise,
                    thresholds.derate,
                    true,
                ),
                ratio(
                    thresholds.lower_fall,
                    thresholds.upper_fall,
                    thresholds.derate,
                    false,
                ),
            ],
        })
    }

    /// The thresholds of the library as fractions of the swing `edge` has
    /// completed.
    pub(super) fn levels(self, edge: Transition) -> (f64, f64) {
        self.levels[edge.index()]
    }

    /// `slew_derate_from_library`: the time an edge takes between the
    /// thresholds of the library is the transition its table states times
    /// this.
    pub(super) fn derate(self) -> f64 {
        self.derate
    }

    /// The time in ps the linear edge of the whole swing takes whose slew, as
    /// the library states it, is `slew_ps`: `slew · derate · 100 /
    /// |upper − lower|`. A slew that is not positive gives a step.
    pub(super) fn ramp_ps(self, edge: Transition, slew_ps: f64) -> f64 {
        let (lower, upper) = self.levels(edge);
        // Not `clamp`, which keeps a NaN.
        #[allow(clippy::manual_clamp)]
        let ramp = (slew_ps * self.derate / (upper - lower))
            .max(0.0)
            .min(f64::MAX);
        ramp
    }

    /// The slew as the library states it of an edge that takes
    /// `transition_ps` between its thresholds.
    pub(super) fn stated(self, transition_ps: f64) -> f64 {
        transition_ps / self.derate
    }

    /// The slew in ps of `edge` on the 10–90 % thresholds, from the one it
    /// has between the thresholds of the library.
    pub(super) fn on_10_90(self, edge: Transition, slew_ps: f64) -> f64 {
        slew_ps * self.ratio[edge.index()]
    }

    /// The slew in ps of `edge` between the thresholds of the library, from
    /// its 10–90 % one.
    pub(super) fn on_library(self, edge: Transition, slew_ps: f64) -> f64 {
        slew_ps / self.ratio[edge.index()]
    }
}

/// The ratio of the 10–90 % transition of an edge to the slew the library's
/// tables state for it: the factor that takes a slew of the library to 10–90
/// %.
///
/// A library that states a derate other than 1.0 has normalized its slews.
/// The derate is the multiplicative factor used to normalize the slews in the
/// library (Liberty User Guide R-2020.09, `slew_derate_from_library`): a
/// transition in a table is the one measured between the library's thresholds
/// divided by it, and the guide gives the factor as that transition over the
/// 10–90 % transition of the same edge. A table value is then a 10–90 %
/// transition, and the ratio is 1.
///
/// A derate of 1.0 is the default, which the format pairs with its default
/// thresholds. With other thresholds it normalizes nothing, so the ratio is
/// taken from the thresholds alone. For that, the edge is the step response
/// of one RC section, `1 − e^(−t/τ)`, whose time between the thresholds `p`
/// and `q` of the swing is `τ · |ln(a / b)|`: `a` and `b` are the distances
/// from the level the edge ends at, `1 − p` and `1 − q` for a rise, `p` and
/// `q` for a fall, so either order of the two thresholds gives the same time.
/// Between 10 and 90 % that time is `τ ln 9`, and the ratio is
/// `ln 9 / |ln(a / b)|`: `ln 9 / ln 4` for 20 and 80 %, and 1 for the defaults
/// themselves.
///
/// This is the response the two-moment slew is exact for, so the same
/// response carries that slew from 10–90 % to the thresholds of a library.
/// It is a model, not the response of anything to a ramp: a linear ramp would
/// give `80 / (upper − lower)` instead.
fn ratio(lower: f64, upper: f64, derate: f64, rising: bool) -> f64 {
    if derate != 1.0 {
        return 1.0;
    }
    let (a, b) = if rising {
        (100.0 - lower, 100.0 - upper)
    } else {
        (lower, upper)
    };
    LN_9 / (a / b).ln().abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(actual: f64, expected: f64) {
        assert!(
            (actual / expected - 1.0).abs() < 1e-12,
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn the_default_thresholds_change_nothing() {
        let scale = SlewScale::new(&SlewThresholds::default()).unwrap();
        assert_eq!(scale.ratio, [1.0, 1.0]);
        assert_eq!(scale.on_10_90(Transition::Fall, 12.5), 12.5);
        assert_eq!(scale.on_library(Transition::Rise, 12.5), 12.5);
    }

    #[test]
    fn thresholds_convert_by_the_step_response_of_one_section() {
        let scale = SlewScale::new(&SlewThresholds {
            lower_rise: 20.0,
            upper_rise: 80.0,
            lower_fall: 20.0,
            upper_fall: 80.0,
            ..SlewThresholds::default()
        })
        .unwrap();
        for edge in [Transition::Rise, Transition::Fall] {
            near(scale.ratio[edge.index()], LN_9 / 4.0_f64.ln());
        }
        // The time between 20 and 80 % of `1 - e^(-t)` is ln 4, between 10
        // and 90 % it is ln 9.
        let t = |level: f64| -(1.0 - level).ln();
        near(
            scale.on_10_90(Transition::Rise, t(0.8) - t(0.2)),
            t(0.9) - t(0.1),
        );
        near(
            scale.on_library(Transition::Rise, t(0.9) - t(0.1)),
            t(0.8) - t(0.2),
        );

        // Either order of the thresholds of a falling edge, and asymmetric
        // thresholds, give the time of the same response.
        let falling = |lower_fall, upper_fall| {
            SlewScale::new(&SlewThresholds {
                lower_fall,
                upper_fall,
                ..SlewThresholds::default()
            })
            .unwrap()
            .ratio[Transition::Fall.index()]
        };
        near(falling(90.0, 10.0), 1.0);
        near(falling(20.0, 80.0), LN_9 / 4.0_f64.ln());
        let t = |level: f64| -level.ln();
        let (low, high) = (30.0, 70.0);
        near(
            falling(low, high),
            (t(0.1) - t(0.9)) / (t(low / 100.0) - t(high / 100.0)),
        );
    }

    #[test]
    fn a_ramp_of_the_whole_swing_follows_the_thresholds_and_the_derate() {
        let scale = SlewScale::new(&SlewThresholds {
            lower_rise: 30.0,
            upper_rise: 80.0,
            lower_fall: 80.0,
            upper_fall: 30.0,
            derate: 0.5,
        })
        .unwrap();
        near(scale.ramp_ps(Transition::Rise, 10.0), 10.0);
        near(scale.ramp_ps(Transition::Fall, 10.0), 10.0);
        near(scale.levels(Transition::Rise).0, 0.3);
        near(scale.levels(Transition::Rise).1, 0.8);
        near(scale.levels(Transition::Fall).0, 0.2);
        near(scale.levels(Transition::Fall).1, 0.7);
        near(scale.stated(5.0), 10.0);
        assert_eq!(scale.ramp_ps(Transition::Rise, -1.0), 0.0);
        assert_eq!(scale.ramp_ps(Transition::Rise, f64::INFINITY), f64::MAX);
    }

    #[test]
    fn a_stated_derate_leaves_nothing_to_convert() {
        // A table value is the transition between the library's thresholds
        // divided by the derate, which is that transition over its 10-90 %
        // transition: the value is a 10-90 % transition.
        let scale = |derate, lower_rise, upper_rise| {
            SlewScale::new(&SlewThresholds {
                derate,
                lower_rise,
                upper_rise,
                ..SlewThresholds::default()
            })
            .unwrap()
        };
        for (lower, upper, derate) in [
            (20.0, 80.0, 0.6),
            (30.0, 70.0, 0.5),
            (10.0, 90.0, 0.5),
            (20.0, 80.0, 0.4),
        ] {
            let converted = scale(derate, lower, upper);
            assert_eq!(converted.ratio, [1.0, 1.0], "({lower}, {upper}, {derate})");
            assert_eq!(converted.on_10_90(Transition::Rise, 10.0), 10.0);
        }
        // The same thresholds without a derate are converted by the step
        // response of one RC section.
        near(
            scale(1.0, 20.0, 80.0).ratio[Transition::Rise.index()],
            LN_9 / 4.0_f64.ln(),
        );
        near(
            scale(1.0, 30.0, 70.0).ratio[Transition::Rise.index()],
            LN_9 / (7.0_f64 / 3.0).ln(),
        );
    }

    #[test]
    fn invalid_thresholds_are_refused() {
        let valid = SlewThresholds::default();
        let refused = |thresholds: &SlewThresholds| {
            let error = SlewScale::new(thresholds).unwrap_err();
            assert!(
                matches!(error, StaError::SlewThresholds { .. }),
                "{error:?}"
            );
        };
        refused(&SlewThresholds {
            lower_rise: 0.0,
            ..valid
        });
        refused(&SlewThresholds {
            upper_rise: 100.0,
            ..valid
        });
        refused(&SlewThresholds {
            lower_fall: f64::NAN,
            ..valid
        });
        refused(&SlewThresholds {
            upper_fall: f64::INFINITY,
            ..valid
        });
        refused(&SlewThresholds {
            upper_rise: 10.0,
            ..valid
        });
        refused(&SlewThresholds {
            derate: 0.0,
            ..valid
        });
        refused(&SlewThresholds {
            derate: -1.0,
            ..valid
        });
        assert_eq!(
            SlewScale::new(&SlewThresholds {
                derate: 0.0,
                ..valid
            })
            .unwrap_err()
            .to_string(),
            "slew_derate_from_library of the analysis options is 0: the thresholds of a transition \
             must differ and lie strictly between 0 and 100 %, and the derate must be a positive \
             number"
        );
    }
}
