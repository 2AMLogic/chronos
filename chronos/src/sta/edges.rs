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
//!
//! The pairs do not depend on where the common period is taken to start, and
//! neither has a tie: a tie would need two edges of one clock as far apart
//! as two edges of the other, which is a common multiple of the periods
//! inside one common period. For clocks of one period the pairs are the
//! first capture edge after the launch edge and the launch edge of the
//! capture's own cycle, as they always were.
//!
//! OpenSTA 3.1.0 picks the same pairs, which `chronos-harness` checks for
//! clocks of periods in the ratios 1:2, 2:1 and 2:3, among others.

use super::Analysis;

/// The most cycles of either clock that the common period of two clocks may
/// span. Two clocks with none within this limit are refused, rather than
/// timed against a guess: [`super::StaError::NoCommonPeriod`].
pub(super) const MAX_COMMON_CYCLES: usize = 1000;

/// Two edges of the two clocks are the same time when they differ by less
/// than this fraction of the common period, which is far above the rounding
/// of the edge times and far below the distance of any two distinct edges of
/// clocks stated in picoseconds.
const CLOSE: f64 = 1e-9;

/// A clock edge: the time of the edge in the first period of the clock's
/// waveform, and the period. A data path counts from one, and a check
/// captures on one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ClockEdge {
    /// The time of the edge in ps in the first period of the waveform.
    pub(super) phase: f64,
    /// The period of the clock in ps.
    pub(super) period: f64,
}

impl ClockEdge {
    pub(super) fn new(phase: f64, period: f64) -> Self {
        Self { phase, period }
    }

    /// The time in ps of the edge `cycles` periods after the first one.
    fn at(self, cycles: f64) -> f64 {
        self.phase + cycles * self.period
    }

    /// The first edge at or after `time`, in cycles from the first one.
    fn first_at_or_after(self, time: f64, close: f64) -> f64 {
        let mut cycles = ((time - self.phase) / self.period).ceil();
        while self.at(cycles) < time - close {
            cycles += 1.0;
        }
        while self.at(cycles - 1.0) >= time - close {
            cycles -= 1.0;
        }
        cycles
    }

    /// The first edge strictly after `time`, in cycles from the first one.
    fn first_after(self, time: f64, close: f64) -> f64 {
        let mut cycles = ((time - self.phase) / self.period).floor() + 1.0;
        while self.at(cycles) <= time + close {
            cycles += 1.0;
        }
        while self.at(cycles - 1.0) > time + close {
            cycles -= 1.0;
        }
        cycles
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
        ((span - capture_cycles as f64 * capture).abs() <= CLOSE * span).then_some(CommonPeriod {
            launch: launch_cycles,
            capture: capture_cycles,
        })
    })
}

/// The edges a check under `analysis` pairs, in cycles of their clocks
/// counted from the first period of each waveform: the launch edge a data
/// path counts from and the capture edge it is timed against. The numbers
/// are whole; where a waveform starts before zero they may be negative, as
/// the edge that far before the first one. `None` where the clocks have no
/// common period within [`MAX_COMMON_CYCLES`].
pub(super) fn paired_edges(
    launch: ClockEdge,
    capture: ClockEdge,
    analysis: Analysis,
) -> Option<(f64, f64)> {
    let common = common_period(launch.period, capture.period)?;
    let close = CLOSE * common.launch as f64 * launch.period;
    Some(match analysis {
        Analysis::Max => {
            let mut best: Option<(f64, f64, f64)> = None;
            for i in 0..common.launch {
                let from = launch.at(i as f64);
                let j = capture.first_after(from, close);
                let distance = capture.at(j) - from;
                if best.is_none_or(|(kept, _, _)| distance < kept) {
                    best = Some((distance, i as f64, j));
                }
            }
            best.map(|(_, i, j)| (i, j))?
        }
        Analysis::Min => {
            let mut best: Option<(f64, f64, f64)> = None;
            for j in 0..common.capture {
                let at = capture.at(j as f64);
                let i = launch.first_at_or_after(at, close);
                let distance = launch.at(i) - at;
                if best.is_none_or(|(kept, _, _)| distance < kept) {
                    best = Some((distance, i, j as f64));
                }
            }
            best.map(|(_, i, j)| (i, j))?
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(phase: f64, period: f64) -> ClockEdge {
        ClockEdge::new(phase, period)
    }

    fn near(actual: Option<(f64, f64)>, expected: (usize, usize)) {
        let (i, j) = expected;
        let (a, b) = actual.expect("a pair of edges");
        assert!(
            (a - i as f64).abs() < 1e-9 && (b - j as f64).abs() < 1e-9,
            "({a}, {b}) is not ({i}, {j})"
        );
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
}
