//! Which edges of two clocks a check pairs. See the [analysis](super) for
//! the required-time equations.
//!
//! Two clocks of periods `a` and `b` repeat together every common period,
//! the least common multiple of the two, where the first spans `n` cycles
//! and the other `m`. Over that period a launch edge of the one is paired
//! with an edge of the other:
//!
//! * Under `Max`, a setup or a recovery check pairs each launch edge of the
//!   common period with the first capture edge strictly after it, and keeps
//!   the pair with the smallest distance: the most demanding setup
//!   relationship of the two clocks.
//! * Under `Min`, a hold or a removal check pairs each capture edge of the
//!   common period with the first launch edge at or after it, and keeps the
//!   pair with the smallest distance: the most demanding hold relationship.
//! * The hold check inferred at a clock gate covers the whole level its
//!   capture edge closes. Each capture edge pairs with the first launch at
//!   or after the opening of that level, so a launch inside the level is
//!   checked against its end ([`gate_hold_edges`]). A clock whose fall is a
//!   whole period after its rise is high for that period ([`high_time`]).
//!
//! The pairs do not depend on where the common period is taken to start, and
//! neither has a tie: a tie would need two edges of one clock as far apart
//! as two edges of the other, which is a common multiple of the periods
//! inside one common period. For ordinary checks on clocks of one period,
//! setup uses the first capture edge after the launch edge and hold uses
//! the launch edge of the capture's own cycle.
//!
//! `chronos-harness` compares ordinary checks with OpenSTA 3.1.0 on clocks of
//! periods in the ratios 1:2, 2:1 and 2:3, among others. At inferred gates
//! OpenSTA can pair a launch in a low level with the previous rise.

use super::Analysis;

/// The most cycles of either clock that the common period of two clocks may
/// span. Two clocks with none within this limit are refused, rather than
/// timed against a guess: [`super::StaError::NoCommonPeriod`].
pub(super) const MAX_COMMON_CYCLES: usize = 1000;

/// The rounding allowed in an edge time or in the span of a common period, as
/// a fraction of the magnitudes it is computed from: a few dozen units in the
/// last place. Times that differ by more are distinct.
const ROUNDING: f64 = 32.0 * f64::EPSILON;

/// The edges of a clock are told apart only where the rounding of their
/// times is below this fraction of the period.
const RESOLUTION: f64 = 1e-6;

/// The most steps that correct the estimate of a cycle number. Where the
/// edges are resolved the estimate is off by no more than one or two.
const MAX_CORRECTIONS: usize = 4;

/// Why [`paired_edges`] pairs no edges of two clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PairError {
    /// They have no common period within [`MAX_COMMON_CYCLES`].
    NoCommonPeriod,
    /// Their waveforms are so far from zero, or from each other, that
    /// adjacent edges cannot be told apart in an `f64`.
    Unresolved,
}

/// The pair of a path that counts from no clock: cycle zero of the capture
/// clock under `Min` and cycle one under `Max`, from launch cycle zero.
pub(super) fn unclocked_edges(analysis: Analysis) -> (f64, f64) {
    (0.0, f64::from(analysis == Analysis::Max))
}

/// A clock edge: the time of the edge in the first period of the clock's
/// waveform, and the period. A data path counts from one, and a check
/// captures on one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ClockEdge {
    /// The time of the edge in ps in the first period of the waveform.
    pub(super) phase: f64,
    /// The time of the edge the arrivals of its clock are propagated from.
    /// It differs from [`ClockEdge::phase`] by whole periods, and only for
    /// a primary clock paired a cycle away from the one its waveform states.
    pub(super) propagated: f64,
    /// The period of the clock in ps.
    pub(super) period: f64,
    /// Whether a generated waveform keeps this edge past its first period,
    /// so that no pair may report an earlier cycle of it.
    pub(super) late: bool,
    /// Earliest time in a late explicit waveform's hold reporting window.
    pub(super) hold_start: Option<f64>,
}

impl ClockEdge {
    pub(super) fn new(phase: f64, period: f64) -> Self {
        Self {
            phase,
            propagated: phase,
            period,
            late: false,
            hold_start: None,
        }
    }

    /// What puts a time propagated on this clock on the cycle of
    /// [`ClockEdge::phase`].
    pub(super) fn translation(self) -> f64 {
        self.phase - self.propagated
    }

    /// The time in ps of the edge `cycles` periods after the first one.
    fn at(self, cycles: f64) -> f64 {
        self.phase + cycles * self.period
    }

    /// The first edge at or after `time`, in cycles from the first one.
    fn first_at_or_after(self, time: f64, close: f64) -> Option<f64> {
        let estimate = ((time - self.phase) / self.period).ceil();
        self.corrected(estimate, |at| at >= time - close)
    }

    /// The first edge strictly after `time`, in cycles from the first one.
    fn first_after(self, time: f64, close: f64) -> Option<f64> {
        let estimate = ((time - self.phase) / self.period).floor() + 1.0;
        self.corrected(estimate, |at| at > time + close)
    }

    /// The first cycle whose edge time is `late` enough, from an estimate of
    /// it. `None` where [`MAX_CORRECTIONS`] steps do not find it.
    fn corrected(self, mut cycles: f64, late: impl Fn(f64) -> bool) -> Option<f64> {
        for _ in 0..MAX_CORRECTIONS {
            if !late(self.at(cycles)) {
                cycles += 1.0;
            } else if late(self.at(cycles - 1.0)) {
                cycles -= 1.0;
            } else {
                return Some(cycles);
            }
        }
        None
    }
}

/// How many cycles of each of two clocks their common period spans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CommonPeriod {
    /// The cycles of the clock with the period `launch`.
    pub(super) launch: usize,
    /// The cycles of the clock with the period `capture`.
    pub(super) capture: usize,
}

/// The common period of two clocks of periods `launch` and `capture` in ps:
/// the least number of cycles of the first that takes the time of a whole
/// number of cycles of the second, where neither number is above
/// [`MAX_COMMON_CYCLES`]. `None` where there is none within the limit: the
/// periods are not commensurate, or their common period is too long.
pub(super) fn common_period(launch: f64, capture: f64) -> Option<CommonPeriod> {
    (1..=MAX_COMMON_CYCLES).find_map(|launch_cycles| {
        let capture_cycles = (launch_cycles as f64 * launch / capture).round();
        let capture_cycles = usize::try_from(capture_cycles as i64).ok()?;
        if capture_cycles == 0 || capture_cycles > MAX_COMMON_CYCLES {
            return None;
        }
        let span = launch_cycles as f64 * launch;
        // Only the rounding of the two products: periods whose cycles differ
        // by any more than that do not repeat together there.
        ((span - capture_cycles as f64 * capture).abs() <= ROUNDING * span).then_some(
            CommonPeriod {
                launch: launch_cycles,
                capture: capture_cycles,
            },
        )
    })
}

/// The edges a check under `analysis` pairs, in cycles of their clocks
/// counted from the first timed edge of each waveform: the launch edge a
/// data path counts from and the capture edge it is timed against. The
/// numbers are whole; where a waveform starts before zero they may be
/// negative, as the edge that far before the first one.
///
/// # Errors
///
/// [`PairError::NoCommonPeriod`] where the clocks have no common period
/// within [`MAX_COMMON_CYCLES`], and [`PairError::Unresolved`] where their
/// adjacent edges cannot be told apart.
pub(super) fn paired_edges(
    launch: ClockEdge,
    capture: ClockEdge,
    analysis: Analysis,
) -> Result<(f64, f64), PairError> {
    pair(launch, capture, analysis, 0.0)
}

/// How long in ps the high level of a waveform with these edges lasts: from
/// the rise to the fall, where a fall before the rise is the one of the next
/// period. Edges that coincide make no level. A fall a whole period after the
/// rise makes one of that period, though both are at one point of it, and a
/// later fall a longer one.
pub(super) fn high_time(rise: f64, fall: f64, period: f64) -> f64 {
    let high = fall - rise;
    // Only the rounding of two edges that coincide, not a level that is all
    // but the whole period.
    let close = ROUNDING * (rise.abs() + fall.abs() + period);
    if high < -close {
        high.rem_euclid(period)
    } else {
        high.max(0.0)
    }
}

/// How long in ps the low level of a waveform with these edges lasts: from
/// the last fall before a rise to that rise. Edges that coincide leave the
/// waveform low for its whole period. A fall one or more whole periods after
/// the rise is at the next rise, and leaves no low level. Any other fall past
/// the period opens the level that the next rise closes, so unlike
/// [`high_time`] this is never longer than the period.
pub(super) fn low_time(rise: f64, fall: f64, period: f64) -> f64 {
    let close = ROUNDING * (rise.abs() + fall.abs() + period);
    let high = high_time(rise, fall, period);
    if high <= close {
        return period;
    }
    let low = (-high).rem_euclid(period);
    // Only rounding keeps the fall off the rise.
    if low <= close || period - low <= close {
        0.0
    } else {
        low
    }
}

/// The edges the hold check of a clock gate pairs, as [`paired_edges`]
/// counts them, where `capture` closes the level of the clock the enable
/// must hold through and `level` is the time in ps that level lasts.
///
/// # Errors
///
/// Those of [`paired_edges`].
pub(super) fn gate_hold_edges(
    launch: ClockEdge,
    capture: ClockEdge,
    level: f64,
) -> Result<(f64, f64), PairError> {
    pair(launch, capture, Analysis::Min, level)
}

/// The pair of [`paired_edges`]. Under `Min` a launch edge counts from
/// `level` ps before the capture edge.
fn pair(
    launch: ClockEdge,
    capture: ClockEdge,
    analysis: Analysis,
    level: f64,
) -> Result<(f64, f64), PairError> {
    let common = common_period(launch.period, capture.period).ok_or(PairError::NoCommonPeriod)?;
    let hold_start = match analysis {
        Analysis::Min => launch.hold_start,
        Analysis::Max => None,
    };
    let scale = launch.phase.abs().max(hold_start.unwrap_or_default())
        + capture.phase.abs()
        + common.launch as f64 * launch.period;
    let close = ROUNDING * scale;
    if !close.is_finite() || close >= RESOLUTION * launch.period.min(capture.period) {
        return Err(PairError::Unresolved);
    }
    let mut best: Option<(f64, f64, f64)> = None;
    let mut keep = |distance: f64, i: f64, j: f64| {
        if best.is_none_or(|(kept, _, _)| distance < kept) {
            best = Some((distance, i, j));
        }
    };
    match analysis {
        Analysis::Max => {
            for i in 0..common.launch {
                let from = launch.at(i as f64);
                let j = capture
                    .first_after(from, close)
                    .ok_or(PairError::Unresolved)?;
                keep(capture.at(j) - from, i as f64, j);
            }
        }
        Analysis::Min => {
            for j in 0..common.capture {
                let at = capture.at(j as f64);
                let i = launch
                    .first_at_or_after(at - level, close)
                    .ok_or(PairError::Unresolved)?;
                keep(launch.at(i) - at, i, j as f64);
            }
        }
    }
    let (_, i, j) = best.ok_or(PairError::NoCommonPeriod)?;
    // Translate the pair by whole common periods if it reaches back
    // before the start of a late waveform.
    let (n, m) = (common.launch as f64, common.capture as f64);
    let delay = |edge: ClockEdge, cycle: f64, span: f64| {
        if edge.late {
            (-cycle / span).ceil().max(0.0)
        } else {
            0.0
        }
    };
    let mut cycles = delay(launch, i, n).max(delay(capture, j, m));
    // A level that is open at zero may pair a launch edge before zero.
    if level > 0.0 && launch.at(i) < -close {
        cycles = cycles.max((-launch.at(i) / (n * launch.period)).ceil());
    }
    // A hold pair reports the capture and the launch that can disturb it.
    // Keep both in the reporting window of a late selected waveform.
    // Shifting by a whole common period preserves their separation.
    if let Some(start) = hold_start {
        cycles = cycles.max(((start - capture.at(j) - close) / (m * capture.period)).ceil());
    }
    Ok((i + cycles * n, j + cycles * m))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(phase: f64, period: f64) -> ClockEdge {
        ClockEdge::new(phase, period)
    }

    fn near(actual: Result<(f64, f64), PairError>, expected: (usize, usize)) {
        let (i, j) = expected;
        let (a, b) = actual.expect("a pair of edges");
        assert!(
            (a - i as f64).abs() < 1e-9 && (b - j as f64).abs() < 1e-9,
            "({a}, {b}) is not ({i}, {j})"
        );
    }

    #[test]
    fn a_gate_hold_pairs_a_launch_inside_the_level_with_the_end_of_it() {
        // The level is open from 10 to 50 ps of every 100.
        let hold = |launch| gate_hold_edges(launch, edge(50.0, 100.0), 40.0);
        near(hold(edge(10.0, 100.0)), (0, 0));
        near(hold(edge(20.0, 100.0)), (0, 0));
        near(hold(edge(50.0, 100.0)), (0, 0));
        near(hold(edge(80.0, 100.0)), (0, 0));
        // Launched before the level opens: the next cycle is the first that
        // can disturb it.
        near(hold(edge(0.0, 100.0)), (1, 0));
        // Other periods: the earliest launch inside any level.
        near(hold(edge(25.0, 50.0)), (0, 0));
        near(hold(edge(75.0, 150.0)), (1, 2));
        near(hold(edge(0.0, 200.0)), (1, 1));
        // A level open at zero is reported on the cycle that opens after it.
        near(
            gate_hold_edges(edge(50.0, 100.0), edge(0.0, 100.0), 50.0),
            (0, 1),
        );
    }

    #[test]
    fn a_waveform_high_for_its_whole_period_is_not_one_without_a_level() {
        for (rise, fall, high) in [
            (0.0, 40.0, 40.0),
            (10.0, 110.0, 100.0),
            (-50.0, 50.0, 100.0),
            (20.0, 20.0, 0.0),
            // The next rise comes before the fall.
            (0.0, 130.0, 130.0),
            // The fall of the period before.
            (50.0, 20.0, 70.0),
            // Rounding makes neither edge the one of another period.
            (0.1 + 0.2, 0.3, 0.0),
            (0.3, 100.1 + 0.2, 100.0),
        ] {
            let found = high_time(rise, fall, 100.0);
            assert!((found - high).abs() < 1e-9, "{rise} {fall}: {found}");
        }
    }

    #[test]
    fn a_low_level_runs_from_the_last_fall_to_the_rise_that_closes_it() {
        for (rise, fall, low) in [
            (0.0, 40.0, 60.0),
            (50.0, 20.0, 30.0),
            // A fall after the next rise opens the level before the one
            // after that.
            (0.0, 130.0, 70.0),
            (10.0, 240.0, 70.0),
            // High for whole periods: never low.
            (10.0, 110.0, 0.0),
            (-50.0, 50.0, 0.0),
            (0.0, 200.0, 0.0),
            (0.3, 100.1 + 0.2, 0.0),
            // Never high: low for the whole period.
            (20.0, 20.0, 100.0),
            (0.1 + 0.2, 0.3, 100.0),
            (0.3, 0.1 + 0.2, 100.0),
        ] {
            let found = low_time(rise, fall, 100.0);
            assert!((found - low).abs() < 1e-9, "{rise} {fall}: {found}");
        }
    }

    #[test]
    fn a_gate_hold_over_a_whole_period_pairs_every_launch_inside_it() {
        // The level ends at 30 ps of every 100 and began 100 ps before.
        let hold = |launch| gate_hold_edges(edge(launch, 100.0), edge(30.0, 100.0), 100.0);
        // Launched on the edge that opens it: the whole level is ahead.
        near(hold(30.0), (0, 1));
        near(hold(0.0), (0, 0));
        near(hold(50.0), (0, 1));
        // The level before the fall at 130 ps began at 0, a period and more.
        let hold = |launch| gate_hold_edges(edge(launch, 100.0), edge(130.0, 100.0), 130.0);
        near(hold(10.0), (0, 0));
        near(hold(50.0), (0, 0));
    }

    #[test]
    fn the_common_period_spans_the_least_whole_cycles_of_each_clock() {
        for (launch, capture, common) in [
            (100.0, 100.0, (1, 1)),
            (100.0, 50.0, (1, 2)),
            (50.0, 100.0, (2, 1)),
            (100.0, 150.0, (3, 2)),
            (150.0, 100.0, (2, 3)),
            (0.3, 0.1, (1, 3)),
            (0.1, 0.3, (3, 1)),
            (7.0, 11.0, (11, 7)),
            (1000.0, 1.0, (1, 1000)),
        ] {
            assert_eq!(
                common_period(launch, capture),
                Some(CommonPeriod {
                    launch: common.0,
                    capture: common.1
                }),
                "{launch} and {capture}"
            );
        }
    }

    #[test]
    fn clocks_without_a_common_period_within_the_limit_have_none() {
        // Not commensurate: pi is irrational.
        assert_eq!(common_period(1.0, std::f64::consts::PI), None);
        assert_eq!(common_period(10.0, 30.0001), None);
        // Commensurate, but beyond the limit.
        assert_eq!(common_period(1001.0, 1.0), None);
        assert_eq!(common_period(1.0, 1001.0), None);
        assert_eq!(common_period(2002.0, 2.0), None);
        // A period that is not positive.
        assert_eq!(common_period(0.0, 10.0), None);
        assert_eq!(common_period(-10.0, 10.0), None);
    }

    #[test]
    fn clocks_of_one_period_keep_the_edges_they_always_had() {
        // A capture later in the cycle than the launch.
        near(
            paired_edges(edge(0.0, 100.0), edge(50.0, 100.0), Analysis::Max),
            (0, 0),
        );
        near(
            paired_edges(edge(0.0, 100.0), edge(50.0, 100.0), Analysis::Min),
            (1, 0),
        );
        // A capture at or before the launch.
        near(
            paired_edges(edge(50.0, 100.0), edge(0.0, 100.0), Analysis::Max),
            (0, 1),
        );
        near(
            paired_edges(edge(50.0, 100.0), edge(0.0, 100.0), Analysis::Min),
            (0, 0),
        );
        // A capture on the launch edge itself.
        near(
            paired_edges(edge(0.0, 100.0), edge(0.0, 100.0), Analysis::Max),
            (0, 1),
        );
        near(
            paired_edges(edge(0.0, 100.0), edge(0.0, 100.0), Analysis::Min),
            (0, 0),
        );
    }

    #[test]
    fn setup_takes_the_closest_capture_edge_and_hold_the_closest_launch_edge() {
        // 60 into 100: the launch edges are at 0, 60, 120, 180, 240 and the
        // capture edges at 0, 100, 200; 180 is 20 before 200, and the launch
        // at 0 is on the capture at 0.
        near(
            paired_edges(edge(0.0, 60.0), edge(0.0, 100.0), Analysis::Max),
            (3, 2),
        );
        near(
            paired_edges(edge(0.0, 60.0), edge(0.0, 100.0), Analysis::Min),
            (0, 0),
        );
        // 100 into 60: the launch edges are at 0, 100, 200 and the capture
        // edges at 0, 60, 120, 180, 240; 100 is 20 before 120.
        near(
            paired_edges(edge(0.0, 100.0), edge(0.0, 60.0), Analysis::Max),
            (1, 2),
        );
        near(
            paired_edges(edge(0.0, 100.0), edge(0.0, 60.0), Analysis::Min),
            (0, 0),
        );
        // 100 into 150: the launch edges are at 0, 100, 200 and the capture
        // edges at 0, 150; 100 is 50 before 150.
        near(
            paired_edges(edge(0.0, 100.0), edge(0.0, 150.0), Analysis::Max),
            (1, 1),
        );
        near(
            paired_edges(edge(0.0, 100.0), edge(0.0, 150.0), Analysis::Min),
            (0, 0),
        );
        // 150 into 100: 150 is 50 before 200.
        near(
            paired_edges(edge(0.0, 150.0), edge(0.0, 100.0), Analysis::Max),
            (1, 2),
        );
        near(
            paired_edges(edge(0.0, 150.0), edge(0.0, 100.0), Analysis::Min),
            (0, 0),
        );
    }

    #[test]
    fn the_pairs_follow_the_phases_of_both_waveforms() {
        // A 60 ps clock `{0 30}` into a 100 ps clock `{10 60}`: the launch
        // at 0 is 10 before the capture at 10, and the capture at 110 is 10
        // before the launch at 120.
        near(
            paired_edges(edge(0.0, 60.0), edge(10.0, 100.0), Analysis::Max),
            (0, 0),
        );
        near(
            paired_edges(edge(0.0, 60.0), edge(10.0, 100.0), Analysis::Min),
            (2, 1),
        );
        // The other way round, a 100 ps clock `{10 60}` into a 60 ps clock
        // `{0 30}`: the launch at 110 is 10 before the capture at 120, and
        // the launch at 10 is 10 after the capture at 0.
        near(
            paired_edges(edge(10.0, 100.0), edge(0.0, 60.0), Analysis::Max),
            (1, 2),
        );
        near(
            paired_edges(edge(10.0, 100.0), edge(0.0, 60.0), Analysis::Min),
            (0, 0),
        );
        // A 150 ps clock `{0 30}` into a 100 ps clock `{55 80}`: the launch
        // at 150 is 5 before the capture at 155, and the capture at 255 is
        // 45 before the launch at 300, the first edge after the common period.
        near(
            paired_edges(edge(0.0, 150.0), edge(55.0, 100.0), Analysis::Max),
            (1, 1),
        );
        near(
            paired_edges(edge(0.0, 150.0), edge(55.0, 100.0), Analysis::Min),
            (2, 2),
        );
        // A capture the launch edge of the last cycle only reaches past
        // the common period: 10 into 100.
        near(
            paired_edges(edge(0.0, 10.0), edge(0.0, 100.0), Analysis::Max),
            (9, 1),
        );
        near(
            paired_edges(edge(0.0, 10.0), edge(0.0, 100.0), Analysis::Min),
            (0, 0),
        );
    }

    #[test]
    fn a_waveform_that_starts_before_zero_pairs_the_same_edges() {
        // The clocks of the first case, 50 ps earlier in their waveforms:
        // the same pairs, counted from the earlier first edges.
        near(
            paired_edges(edge(-50.0, 60.0), edge(-50.0, 100.0), Analysis::Max),
            (3, 2),
        );
        near(
            paired_edges(edge(-50.0, 60.0), edge(-50.0, 100.0), Analysis::Min),
            (0, 0),
        );
    }

    #[test]
    fn a_small_phase_difference_of_long_periods_keeps_the_edges_apart() {
        // 1000 cycles of 1 998 000 ps are 999 of 2 000 000 ps. The capture
        // 1 ps after the launch is a pair, not the launch edge itself.
        let (launch, capture) = (edge(0.0, 1_998_000.0), edge(1.0, 2_000_000.0));
        near(paired_edges(launch, capture, Analysis::Max), (0, 0));
        // For hold that capture is matched by the next launch, not by the
        // one 1 ps before it.
        let (i, j) = paired_edges(launch, capture, Analysis::Min).expect("a pair");
        assert!(launch.at(i) >= capture.at(j), "({i}, {j})");
    }

    #[test]
    fn periods_one_picosecond_from_a_common_period_have_none() {
        // The two spans differ by exactly 1 ps in about 2e9 ps.
        assert_eq!(common_period(1_998_001.0, 2_000_001.0), None);
    }

    #[test]
    fn edges_that_an_f64_cannot_tell_apart_are_refused() {
        for (launch, capture) in [(1e30, 0.0), (0.0, -1e30), (1e30, 1e30), (f64::MAX, 0.0)] {
            for analysis in [Analysis::Max, Analysis::Min] {
                assert_eq!(
                    paired_edges(edge(launch, 100.0), edge(capture, 150.0), analysis),
                    Err(PairError::Unresolved),
                    "{launch} and {capture}"
                );
            }
        }
    }
}
