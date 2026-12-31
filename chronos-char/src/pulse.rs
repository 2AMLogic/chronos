//! Minimum high and low pulse widths (Liberty Reference Manual R-2020.09,
//! timing group, min_pulse_width). Test both stored bits at each width.

use super::flop::{at_rail, captured, Output, Pins, CAPTURE_TOLERANCE};
use super::search::{self, Missing, SearchError};
use super::{other, Constraint, Error, Job, Measurement};
use chronos::sta::Transition::{self, Fall, Rise};

/// One transient measuring a clock pulse or a latch enable pulse. Waveforms
/// are piecewise linear (ps, volts) and start at time zero. Other outputs
/// are unloaded and all asynchronous pins are inactive.
#[derive(Debug)]
pub struct PulseTrial<'a> {
    pub clock: &'a str,
    pub data: &'a str,
    pub output: &'a str,
    pub clock_pwl: Vec<(f64, f64)>,
    pub data_pwl: [(f64, f64); 3],
    pub load_ff: f64,
    /// Read the initialized bit or test a closed latch's isolation.
    pub probe: PulseProbe,
    /// Wait for settling beyond this time before reading the new level.
    pub horizon_ps: f64,
    /// Largest time step that resolves the shortest stimulus ramp.
    pub max_step_ps: f64,
}

/// How to observe the old bit during a pulse trial.
#[derive(Debug, Clone, Copy)]
pub enum PulseProbe {
    /// Sample Q at this time in ps, before the pulse begins.
    Initial(f64),
    /// Read the minimum Q if the old level is high, or the maximum if it
    /// is low, over this interval in ps. Feedthrough beyond the old rail
    /// is consistent with retaining the old logic level.
    Hold {
        high: bool,
        from_ps: f64,
        until_ps: f64,
    },
}

impl PulseProbe {
    pub(super) fn end(self) -> f64 {
        match self {
            Self::Initial(at) => at,
            Self::Hold { until_ps, .. } => until_ps,
        }
    }
}

/// One point of a pin's 1-D minimum pulse width table.
#[derive(Debug, Clone, PartialEq)]
pub struct PulseWidthReport {
    pub cell: String,
    pub pin: String,
    /// Rise begins a high pulse and fall a low pulse.
    pub edge: Transition,
    pub clock_slew_ps: f64,
    pub width_ps: f64,
    /// Simulated transients across both starting bits.
    pub runs: usize,
}

// Ramp times and input crossing heights, measured from the rail where
// the pulse starts. Height is 0 there and 1 at the opposite rail.
struct Shape {
    opening_ramp: f64,
    returning_ramp: f64,
    opening_height: f64,
    returning_height: f64,
}

impl Shape {
    fn floor(&self) -> f64 {
        ((self.returning_height - self.opening_height) * self.opening_ramp)
            .max((self.opening_height - self.returning_height) * self.returning_ramp)
    }

    fn append(&self, points: &mut Vec<(f64, f64)>, at: f64, width: f64, from: f64, to: f64) {
        let start = at - self.opening_height * self.opening_ramp;
        let end = at + width + self.returning_height * self.returning_ramp;
        points.push((start, from));
        if start + self.opening_ramp < end - self.returning_ramp {
            points.push((start + self.opening_ramp, to));
            points.push((end - self.returning_ramp, to));
        } else {
            // Intersect the two slopes before the rail. Keep the requested
            // threshold times even when there is no full-swing plateau.
            let peak = (width
                + self.opening_height * self.opening_ramp
                + self.returning_height * self.returning_ramp)
                / (self.opening_ramp + self.returning_ramp);
            points.push((start + peak * self.opening_ramp, from + peak * (to - from)));
        }
        points.push((end, from));
    }
}

/// The latch's hold constraint and its open data-to-output readings on the
/// observed pin. The isolation probe uses the first data slew and load.
pub(super) struct Isolation<'a> {
    pub hold: &'a Constraint<'a>,
    pub through: &'a [Measurement],
}

struct Point<'a> {
    pins: &'a Pins<'a>,
    output: &'a Output<'a>,
    latch: Option<&'a Isolation<'a>>,
    edge: Transition,
    row: usize,
    shape: Shape,
}

impl Point<'_> {
    /// Initialize the old bit, challenge it with the new D, and probe Q.
    /// Only the trailing clock edge moves between trials of one point.
    fn trial(
        &self,
        job: &Job<'_>,
        data_edge: Transition,
        width: f64,
        upper: f64,
    ) -> Result<(PulseTrial<'_>, Transition), Error> {
        let sweep = job.sweep;
        let t = job.thresholds;
        let settings = sweep.setup_hold;
        let volts = sweep.corner.voltage;
        let shape = &self.shape;
        let output_edge = captured(data_edge == Fall, self.output.inverting);
        let data_ramp = t.ramp_ps(sweep.slews_ps[0], data_edge)?;
        let data_lead = super::ramp_lead(data_edge, t.input_rise, t.input_fall, 100.0) * data_ramp;
        let spacing =
            settings.settled_ps + 2.0 * shape.opening_ramp.max(shape.returning_ramp).max(data_ramp);
        let at = 4.0 * spacing;
        let active = if self.pins.clock_edge == Rise {
            volts
        } else {
            0.0
        };
        let mut clock = vec![(0.0, volts - active)];
        // Initialize with old D. An active pulse starts after a
        // full return. An inactive pulse begins at the active level.
        let active_pulse = self.edge == self.pins.clock_edge;
        let (from, to) = if active_pulse {
            clock.extend([
                (spacing, volts - active),
                (spacing + shape.opening_ramp, active),
                (2.0 * spacing, active),
                (2.0 * spacing + shape.returning_ramp, volts - active),
            ]);
            (volts - active, active)
        } else {
            clock.extend([
                (spacing, volts - active),
                (spacing + shape.returning_ramp, active),
            ]);
            (active, volts - active)
        };
        shape.append(&mut clock, at, width, from, to);

        let (data_at, probe) = match self.latch {
            Some(isolation) if !active_pulse => {
                // The data's crossing is beyond the measured hold
                // and its ramp starts after the full closing edge.
                // Neither moves as the reopening edge moves.
                let hold = if data_edge == Rise {
                    &isolation.hold.rise
                } else {
                    &isolation.hold.fall
                };
                let hold =
                    hold.as_ref().expect("latch hold table")[self.row * sweep.slews_ps.len()];
                let after = (hold + settings.limits.resolution_ps)
                    .max((1.0 - shape.opening_height) * shape.opening_ramp + data_lead);
                let open = isolation.through[usize::from(output_edge == Fall)];
                let probe_delay =
                    (open.delay_ps + open.slew_ps * t.slew.derate).max(data_ramp - data_lead);
                let data_at = at + after;
                (
                    data_at,
                    PulseProbe::Hold {
                        high: output_edge == Fall,
                        from_ps: data_at - data_lead,
                        until_ps: data_at + probe_delay,
                    },
                )
            }
            _ => (3.0 * spacing, PulseProbe::Initial(at - shape.opening_ramp)),
        };
        let old = if data_edge == Fall { volts } else { 0.0 };
        let horizon_ps = (at + upper + shape.returning_ramp).max(probe.end()) + spacing;
        if !horizon_ps.is_finite() {
            return Err(Error::Invalid("pulse timeline exceeds finite time".into()));
        }
        let trial = PulseTrial {
            clock: self.pins.clock,
            data: self.pins.data,
            output: self.output.pin,
            clock_pwl: clock,
            data_pwl: [
                (0.0, old),
                (data_at - data_lead, old),
                (data_at + data_ramp - data_lead, volts - old),
            ],
            load_ff: sweep.loads_ff[0],
            probe,
            horizon_ps,
            max_step_ps: shape.opening_ramp.min(shape.returning_ramp).min(data_ramp) / 100.0,
        };
        Ok((trial, output_edge))
    }

    fn search(&self, job: &Job<'_>) -> Result<PulseWidthReport, Error> {
        let limits = job.sweep.setup_hold.limits;
        let volts = job.sweep.corner.voltage;
        let floor = self.shape.floor();
        // A full-swing reference stays at its rail for one settled phase.
        // The data setup/hold search limit can be shorter than a valid pulse.
        let upper = (1.0 - self.shape.opening_height) * self.shape.opening_ramp
            + job.sweep.setup_hold.settled_ps
            + (1.0 - self.shape.returning_height) * self.shape.returning_ramp;
        let slew = job.sweep.slews_ps[self.row];
        let no_bracket = |missing| Error::NoPulseBracket {
            cell: job.cell.name.clone(),
            pin: self.pins.clock.to_string(),
            edge: self.edge,
            clock_slew_ps: slew,
            missing,
            floor_ps: floor,
            limit_ps: upper,
        };

        let mut runs = 0;
        let mut passes = |width| {
            for data_edge in [Rise, Fall] {
                let (trial, output_edge) = self.trial(job, data_edge, width, upper)?;
                let [before, after] = job.simulator.pulse(job.cell, job.sweep.corner, &trial)?;
                runs += 1;
                if !before.is_finite() || !after.is_finite() {
                    return Err(Error::Measurement(format!(
                        "{}/{}: invalid pulse readings [{before}, {after}]",
                        job.cell.name, self.pins.clock
                    )));
                }
                let held = match trial.probe {
                    PulseProbe::Initial(_) => at_rail(before, other(output_edge), volts),
                    PulseProbe::Hold { high: true, .. } => {
                        before >= (1.0 - CAPTURE_TOLERANCE) * volts
                    }
                    PulseProbe::Hold { high: false, .. } => before <= CAPTURE_TOLERANCE * volts,
                };
                if !held || !at_rail(after, output_edge, volts) {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        match (passes(floor)?, passes(upper)?) {
            (false, true) => (),
            (true, true) => return Err(no_bracket(Missing::Fail)),
            (false, false) => return Err(no_bracket(Missing::Pass)),
            (true, false) => {
                return Err(Error::Measurement(format!(
                "{}/{} {} pulse at {slew} ps slew passed at {floor} ps and failed at {upper} ps",
                job.cell.name, self.pins.clock, self.edge,
            )))
            }
        }
        let found =
            search::bisect(floor, upper, limits.resolution_ps, passes).map_err(|e| match e {
                SearchError::Trial(e) => e,
                e => {
                    Error::Measurement(format!("{}/{} pulse: {e}", job.cell.name, self.pins.clock))
                }
            })?;
        Ok(PulseWidthReport {
            cell: job.cell.name.clone(),
            pin: self.pins.clock.to_string(),
            edge: self.edge,
            clock_slew_ps: slew,
            width_ps: found.passing_ps,
            runs,
        })
    }
}

pub(super) fn table<'a>(
    job: &Job<'_>,
    pins: Pins<'a>,
    output: &Output<'_>,
    latch: Option<Isolation<'_>>,
    report: &mut Vec<PulseWidthReport>,
) -> Result<Constraint<'a>, Error> {
    let t = job.thresholds;
    let mut widths = [Vec::new(), Vec::new()];
    for (values, edge) in widths.iter_mut().zip([Rise, Fall]) {
        let (opening_height, returning_height) = match edge {
            Rise => (t.input_rise / 100.0, t.input_fall / 100.0),
            Fall => (1.0 - t.input_fall / 100.0, 1.0 - t.input_rise / 100.0),
        };
        for (row, &slew) in job.sweep.slews_ps.iter().enumerate() {
            let point = Point {
                pins: &pins,
                output,
                latch: latch.as_ref(),
                edge,
                row,
                shape: Shape {
                    opening_ramp: t.ramp_ps(slew, edge)?,
                    returning_ramp: t.ramp_ps(slew, other(edge))?,
                    opening_height,
                    returning_height,
                },
            };
            let found = point.search(job)?;
            values.push(found.width_ps);
            report.push(found);
        }
    }
    let [rise, fall] = widths;
    Ok(Constraint {
        pin: pins.clock,
        related: pins.clock,
        timing_type: "min_pulse_width",
        rise: Some(rise),
        fall: Some(fall),
    })
}
