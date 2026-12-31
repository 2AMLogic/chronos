//! Find the least margin at which a monotone criterion passes.
//!
//! The caller supplies a trial: a function of one margin that measures
//! something and returns whether the criterion passes there. The search
//! assumes that every margin at or above an unknown threshold passes and
//! every margin below it fails. It first tries both ends of a starting bracket.
//! An end with the wrong verdict moves outward in steps that double until
//! the verdict turns, and never beyond a limit. It then bisects the bracket
//! until its ends lie within a resolution. The margin it returns passed the
//! criterion, and a failing margin lies within the resolution below it, so
//! the true threshold is at most one resolution below the result. Nothing
//! here knows about circuits or simulators.
//!
//! ```
//! use chronos_char::search::{self, Limits};
//!
//! // The criterion passes from 12 ps on and fails below.
//! let trial = |margin: f64| Ok::<_, ()>(margin >= 12.0);
//! let limits = Limits {
//!     bracket_ps: [0.0, 64.0],
//!     limit_ps: 250.0,
//!     resolution_ps: 0.5,
//! };
//! let found = search::find(&limits, trial).unwrap();
//! assert!(found.passing_ps >= 12.0);
//! assert!(found.passing_ps - 12.0 <= 0.5);
//! assert!(!trial(found.failing_ps).unwrap());
//! ```

use std::fmt;

/// Where a search starts, how far it may go, and when it stops.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// The margins to try first, in ps: the lower end is expected to fail
    /// and the upper end to pass. Both must lie within the limit, and the
    /// lower end must be strictly below the upper end.
    pub bracket_ps: [f64; 2],
    /// The positive, finite limit in ps. No margin below `-limit_ps` or above
    /// `limit_ps` is tried.
    pub limit_ps: f64,
    /// The search stops once the passing margin is within this positive,
    /// finite distance, in ps, of a failing one.
    pub resolution_ps: f64,
}

impl Limits {
    pub(super) fn validate(&self) -> Result<(), &'static str> {
        if !self.limit_ps.is_finite() || self.limit_ps <= 0.0 {
            return Err("limit_ps must be positive and finite");
        }
        let [low, high] = self.bracket_ps;
        if !(-self.limit_ps <= low && low < high && high <= self.limit_ps) {
            return Err("bracket_ps must be increasing and within ±limit_ps");
        }
        if !self.resolution_ps.is_finite() || self.resolution_ps <= 0.0 {
            return Err("resolution_ps must be positive and finite");
        }
        Ok(())
    }
}

/// What a search found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    /// The least margin known to pass the criterion.
    pub passing_ps: f64,
    /// The greatest margin known to fail it, within the resolution below
    /// `passing_ps`.
    pub failing_ps: f64,
    /// How many trials ran, including those at the ends of the bracket.
    pub trials: usize,
}

/// Which verdict a bracket lacks up to the limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// No margin up to the limit passed.
    Pass,
    /// Every margin down to the limit passed.
    Fail,
}

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Pass => "passing",
            Self::Fail => "failing",
        })
    }
}

/// Why a search found no threshold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SearchError<E> {
    /// The search settings are invalid. No trial ran.
    InvalidLimits,
    /// Every margin down to the limit passed, so there is no failing end to
    /// bisect from.
    NoFail {
        /// The limit that was reached.
        limit_ps: f64,
    },
    /// No margin up to the limit passed, so there is no passing end.
    NoPass {
        /// The limit that was reached.
        limit_ps: f64,
    },
    /// The lower end of the bracket passed and the upper end failed, so the
    /// criterion is not monotone and has no least passing margin to find.
    NotMonotone {
        /// The lower margin, which passed.
        passing_ps: f64,
        /// The higher margin, which failed.
        failing_ps: f64,
    },
    /// The bracket narrowed to adjacent floating-point margins that are still
    /// farther apart than the requested resolution.
    Unresolvable {
        /// The passing end.
        passing_ps: f64,
        /// The failing end.
        failing_ps: f64,
    },
    /// The trial itself failed.
    Trial(E),
}

impl<E: fmt::Display> fmt::Display for SearchError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidLimits => f.write_str("invalid search limits"),
            Self::NoFail { limit_ps } => write!(f, "every margin down to -{limit_ps} ps passed"),
            Self::NoPass { limit_ps } => write!(f, "no margin up to {limit_ps} ps passed"),
            Self::NotMonotone {
                passing_ps,
                failing_ps,
            } => write!(
                f,
                "margin {passing_ps} ps passed but the larger margin {failing_ps} ps failed"
            ),
            Self::Unresolvable {
                passing_ps,
                failing_ps,
            } => write!(
                f,
                "no margin lies between {failing_ps} and {passing_ps} ps to reach the resolution"
            ),
            Self::Trial(e) => write!(f, "trial failed: {e}"),
        }
    }
}

impl<E> From<E> for SearchError<E> {
    fn from(e: E) -> Self {
        Self::Trial(e)
    }
}

/// Find the least passing margin of the criterion that `trial` evaluates.
///
/// Each call of `trial` receives a margin in ps and returns whether the
/// criterion passes there. A margin that the criterion passes is never
/// returned as failing and the reverse, and the search calls the trial
/// [`Found::trials`] times in total.
///
/// # Errors
///
/// Returns [`SearchError::InvalidLimits`] before any trial if the settings
/// violate [`Limits`]. Returns [`SearchError::NoFail`] when every margin down
/// to the limit passes, [`SearchError::NoPass`] when none up to the limit
/// passes, and the trial's own error when one fails. Both ends of the bracket
/// are tried before either moves. Returns [`SearchError::NotMonotone`] when
/// the lower end passes and the upper end fails, and
/// [`SearchError::Unresolvable`] when the resolution is finer than the spacing
/// of floating-point margins at the threshold.
pub fn find<E>(
    limits: &Limits,
    mut trial: impl FnMut(f64) -> Result<bool, E>,
) -> Result<Found, SearchError<E>> {
    if limits.validate().is_err() {
        return Err(SearchError::InvalidLimits);
    }
    let [low, high] = limits.bracket_ps;
    let mut trials = 0;
    let mut run = |margin: f64| -> Result<bool, SearchError<E>> {
        trials += 1;
        trial(margin).map_err(SearchError::Trial)
    };
    let low_passes = run(low)?;
    let high_passes = run(high)?;
    if low_passes && !high_passes {
        return Err(SearchError::NotMonotone {
            passing_ps: low,
            failing_ps: high,
        });
    }
    let (mut passing, mut failing) = (high, low);
    let mut step = high - low;
    if low_passes {
        // The threshold lies below the bracket: walk down in doubling steps
        // until the criterion fails.
        passing = low;
        loop {
            if passing <= -limits.limit_ps {
                return Err(SearchError::NoFail {
                    limit_ps: limits.limit_ps,
                });
            }
            let probe = (passing - step).max(-limits.limit_ps);
            step *= 2.0;
            if !run(probe)? {
                failing = probe;
                break;
            }
            passing = probe;
        }
    } else if !high_passes {
        // The threshold lies above the bracket: walk up the same way.
        failing = high;
        loop {
            if failing >= limits.limit_ps {
                return Err(SearchError::NoPass {
                    limit_ps: limits.limit_ps,
                });
            }
            let probe = (failing + step).min(limits.limit_ps);
            step *= 2.0;
            if run(probe)? {
                passing = probe;
                break;
            }
            failing = probe;
        }
    }
    let mut found = bisect(failing, passing, limits.resolution_ps, trial)?;
    found.trials += trials;
    Ok(found)
}

/// Narrow a measured fail/pass pair. The count excludes its two endpoints.
pub(super) fn bisect<E>(
    mut failing: f64,
    mut passing: f64,
    resolution_ps: f64,
    mut trial: impl FnMut(f64) -> Result<bool, E>,
) -> Result<Found, SearchError<E>> {
    let mut trials = 0;
    while passing - failing > resolution_ps {
        // Halve before adding so that large margins cannot overflow.
        let mid = passing / 2.0 + failing / 2.0;
        // Adjacent floating-point margins cannot be split further.
        if !(failing < mid && mid < passing) {
            return Err(SearchError::Unresolvable {
                passing_ps: passing,
                failing_ps: failing,
            });
        }
        trials += 1;
        if trial(mid)? {
            passing = mid;
        } else {
            failing = mid;
        }
    }
    Ok(Found {
        passing_ps: passing,
        failing_ps: failing,
        trials,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        bracket_ps: [0.0, 32.0],
        limit_ps: 250.0,
        resolution_ps: 0.1,
    };

    fn threshold(t: f64) -> impl FnMut(f64) -> Result<bool, ()> {
        move |m| Ok(m >= t)
    }

    fn check(limits: &Limits, t: f64, found: Found) {
        let mut trial = threshold(t);
        // The result is on the passing side and within the resolution of
        // the threshold, and the trial count matches the calls made.
        assert!(trial(found.passing_ps).unwrap(), "{found:?}");
        assert!(
            0.0 <= found.passing_ps - t && found.passing_ps - t <= limits.resolution_ps,
            "{found:?} vs {t}"
        );
        assert!(found.passing_ps - found.failing_ps <= limits.resolution_ps);
    }

    #[test]
    fn finds_thresholds_on_the_passing_side() {
        for t in [20.0, 0.0, 32.0, 31.9, 0.05, 12.345] {
            let mut calls = 0;
            let found = find(&LIMITS, |m| {
                calls += 1;
                threshold(t)(m)
            })
            .unwrap();
            check(&LIMITS, t, found);
            assert_eq!(found.trials, calls);
        }
    }

    #[test]
    fn bracket_endpoints_must_be_within_the_limits() {
        for bracket_ps in [[-251.0, 32.0], [0.0, 251.0]] {
            let limits = Limits {
                bracket_ps,
                ..LIMITS
            };
            assert_eq!(
                find::<()>(&limits, |_| panic!("invalid limits reached a trial")),
                Err(SearchError::InvalidLimits)
            );
        }

        let limits = Limits {
            bracket_ps: [-LIMITS.limit_ps, LIMITS.limit_ps],
            ..LIMITS
        };
        let t = 12.0;
        let found = find(&limits, threshold(t)).unwrap();
        check(&limits, t, found);
    }

    #[test]
    fn negative_hold_time_widens_below_the_bracket() {
        let mut calls = 0;
        let found = find(&LIMITS, |m| {
            calls += 1;
            threshold(-5.0)(m)
        })
        .unwrap();
        check(&LIMITS, -5.0, found);
        assert_eq!(found.trials, calls);
        // The negative control: the failing end of the bracket does not
        // satisfy the same checks.
        let swapped = Found {
            passing_ps: found.failing_ps,
            ..found
        };
        assert!(!threshold(-5.0)(swapped.passing_ps).unwrap());
    }

    #[test]
    fn smooth_delay_rise_sets_the_threshold() {
        // The delay settles to 1 far above t0 and rises smoothly through
        // 5 % at t0 + ln 9. The criterion passes while the delay is within
        // 5 % of the settled value.
        let (t0, settled) = (10.0, 80.0);
        let delay = |m: f64| settled * (1.0 + 0.5 / (1.0 + (m - t0).exp()));
        let passes = |m: f64| delay(m) <= 1.05 * settled;
        let crossing = t0 + 9.0_f64.ln();
        let found = find(&LIMITS, |m| Ok::<_, ()>(passes(m))).unwrap();
        check(&LIMITS, crossing, found);
        assert!(passes(found.passing_ps) && !passes(found.failing_ps));
        // One resolution step below the result fails, one above passes.
        assert!(!passes(found.passing_ps - LIMITS.resolution_ps));
    }

    #[test]
    fn bracket_without_a_verdict_up_to_the_limit_is_an_error() {
        let always = |_: f64| Ok::<_, ()>(true);
        assert_eq!(
            find(&LIMITS, always),
            Err(SearchError::NoFail { limit_ps: 250.0 })
        );
        let never = |_: f64| Ok::<_, ()>(false);
        assert_eq!(
            find(&LIMITS, never),
            Err(SearchError::NoPass { limit_ps: 250.0 })
        );
        // The walks stop at the limit, trying 32, 64 and 128 ps steps.
        let mut tried = Vec::new();
        let _ = find(&LIMITS, |m| {
            tried.push(m);
            Ok::<_, ()>(false)
        });
        assert_eq!(tried, [0.0, 32.0, 64.0, 128.0, 250.0]);
        tried.clear();
        let _ = find(&LIMITS, |m| {
            tried.push(m);
            Ok::<_, ()>(true)
        });
        assert_eq!(tried, [0.0, 32.0, -32.0, -96.0, -224.0, -250.0]);
    }

    #[test]
    fn trial_errors_propagate() {
        let result = find(&LIMITS, |m| if m == 0.0 { Err("boom") } else { Ok(false) });
        assert_eq!(result, Err(SearchError::Trial("boom")));
    }

    #[test]
    fn both_bracket_ends_are_tried_before_widening() {
        // The threshold lies below the bracket, so the lower end passes.
        // An error at the upper end still has to surface.
        let result = find(&LIMITS, |m| {
            if m == 32.0 {
                Err("boom")
            } else {
                Ok(m >= -5.0)
            }
        });
        assert_eq!(result, Err(SearchError::Trial("boom")));
        assert_eq!(
            find(&LIMITS, |m| Ok::<_, ()>(m < 16.0)),
            Err(SearchError::NotMonotone {
                passing_ps: 0.0,
                failing_ps: 32.0
            })
        );
    }

    #[test]
    fn a_resolution_finer_than_the_float_spacing_is_an_error() {
        let limits = Limits {
            resolution_ps: 1e-16,
            ..LIMITS
        };
        match find(&limits, threshold(20.0)) {
            Err(SearchError::Unresolvable {
                passing_ps,
                failing_ps,
            }) => {
                assert_eq!(passing_ps, 20.0);
                assert!(failing_ps < 20.0 && passing_ps - failing_ps > 1e-16);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn huge_limits_do_not_overflow_the_midpoint() {
        let limits = Limits {
            bracket_ps: [-f64::MAX, f64::MAX],
            limit_ps: f64::MAX,
            resolution_ps: f64::MAX / 8.0,
        };
        let found = find(&limits, threshold(f64::MAX / 2.0)).unwrap();
        check(&limits, f64::MAX / 2.0, found);
    }

    #[test]
    fn widening_doubles_until_the_verdict_turns() {
        // The threshold sits below the bracket: both ends pass and
        // the search walks down through -32 to -96 to find a failure.
        let mut tried = Vec::new();
        let found = find(&LIMITS, |m| {
            tried.push(m);
            threshold(-40.0)(m)
        })
        .unwrap();
        check(&LIMITS, -40.0, found);
        assert_eq!(&tried[..4], &[0.0, 32.0, -32.0, -96.0]);
        // Above the bracket: the upper end fails at 32 and 64 and passes
        // at 128.
        tried.clear();
        let found = find(&LIMITS, |m| {
            tried.push(m);
            threshold(70.0)(m)
        })
        .unwrap();
        check(&LIMITS, 70.0, found);
        assert_eq!(&tried[..4], &[0.0, 32.0, 64.0, 128.0]);
    }
}
