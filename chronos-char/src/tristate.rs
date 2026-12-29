//! The measurements a `three_state` condition adds to a combinational cell:
//! its enable and disable arcs, its disabled leakage and the capacitance of
//! its released output. The delay tables of a release follow the direction
//! the output moves under the pull: `cell_rise` is the release from low and
//! `cell_fall` the release from high.

use super::arcs::{Control, ThreeState};
use super::{high_inputs, Error, Held, Job, Measurement, Pull, Stimulus, Timing, RELEASE_SWING};
use chronos::liberty::TimingSense;
use chronos::sta::Transition::{Fall, Rise};
use std::collections::BTreeMap;

impl<'a> Job<'a> {
    /// The leakage current of every input state by its mask. A state that
    /// releases the output takes the larger of the two with the output held
    /// at ground and at the supply.
    pub(super) fn three_state_leakage(
        &self,
        inputs: &[&str],
        t: &ThreeState<'_>,
    ) -> Result<Vec<f64>, Error> {
        let states = held(inputs, t);
        let mut driven = self.leakage(inputs, |mask| !t.released[mask])?.into_iter();
        let amperes = self
            .simulator
            .held_leakage(self.cell, self.sweep.corner, &states)?;
        self.expect(states.len(), amperes.len(), "held leakage")?;
        let mut held = self.finite_leakage(amperes)?.into_iter();
        Ok(t.released
            .iter()
            .map(|&released| {
                if released {
                    let mut next = || held.next().expect("two per released state");
                    next().max(next())
                } else {
                    driven.next().expect("one per driven state")
                }
            })
            .collect())
    }

    /// Append the enable and disable arcs of each control, add their input
    /// charges to `caps` and set the capacitance of the released output.
    pub(super) fn three_state_tables<'p>(
        &self,
        inputs: &[&'p str],
        t: &ThreeState<'p>,
        caps: &mut BTreeMap<&'p str, f64>,
        timings: &mut Vec<Timing<'p>>,
    ) -> Result<(), Error> {
        let volts = self.sweep.corner.voltage;
        for control in &t.controls {
            let input = inputs[control.input];
            for release in [false, true] {
                let mut values: Vec<Option<Measurement>> = Vec::new();
                for switch in &control.switches {
                    let high = high_inputs(inputs, switch.high);
                    let rises = switch.enables_on_rise != release;
                    let points =
                        self.switch_grid(input, t.output, &high, rises, switch.level, release)?;
                    let measured = self.simulated(input, t.output, &points)?;
                    values.resize(2 * measured.len(), None);
                    // The delay table of the direction the output moves.
                    let falls = switch.level == release;
                    for (i, value) in measured.into_iter().enumerate() {
                        let cap = value.charge_fc.abs() / volts;
                        let max = caps.entry(input).or_insert(cap);
                        *max = max.max(cap);
                        let best = &mut values[2 * i + usize::from(falls)];
                        if best.is_none_or(|best| value.delay_ps > best.delay_ps) {
                            *best = Some(value);
                        }
                    }
                }
                timings.push(Timing {
                    pin: t.output,
                    related: input,
                    sense: sense(control, release),
                    timing_type: if release {
                        "three_state_disable"
                    } else {
                        "three_state_enable"
                    },
                    alone: None,
                    values: values
                        .into_iter()
                        .map(|v| v.expect("a control switches at both levels"))
                        .collect(),
                });
            }
        }
        caps.insert(t.output, self.released_capacitance(inputs, t)?);
        Ok(())
    }

    // The largest charge per volt over both edges of every released state,
    // at the ramp of the fastest input slew.
    fn released_capacitance(&self, inputs: &[&str], t: &ThreeState<'_>) -> Result<f64, Error> {
        let states = held(inputs, t);
        let ramp_ps = self.thresholds.ramp_ps(self.sweep.slews_ps[0], Rise)?;
        let charges = self
            .simulator
            .held_charge(self.cell, self.sweep.corner, ramp_ps, &states)?;
        self.expect(states.len(), charges.len(), "held charge")?;
        let mut largest: f64 = 0.0;
        for charge in charges {
            let cap = charge.abs() / self.sweep.corner.voltage;
            if !cap.is_finite() {
                return Err(Error::Measurement(format!(
                    "{}/{}: released output charge {charge} fC",
                    self.cell.name, t.output
                )));
            }
            largest = largest.max(cap);
        }
        Ok(largest)
    }

    fn expect(&self, expected: usize, got: usize, what: &str) -> Result<(), Error> {
        if expected == got {
            Ok(())
        } else {
            Err(Error::Measurement(format!(
                "{}: expected {expected} {what} results, got {got}",
                self.cell.name
            )))
        }
    }

    // Every slew and load of one switch of a control, in row-major order.
    // An enable starts from the pull at the rail opposite to the level and
    // a release starts from the level, pulled to the opposite rail.
    fn switch_grid<'s>(
        &self,
        input: &'s str,
        output: &'s str,
        high: &'s [&'s str],
        input_rises: bool,
        level: bool,
        release: bool,
    ) -> Result<Vec<Stimulus<'s>>, Error> {
        let t = self.thresholds;
        let volts = self.sweep.corner.voltage;
        let percent = |p: f64| p * volts / 100.0;
        let input_edge = if input_rises { Rise } else { Fall };
        let output_edge = if level != release { Rise } else { Fall };
        let output_v = if release {
            let moved = RELEASE_SWING * volts;
            if level {
                volts - moved
            } else {
                moved
            }
        } else {
            percent(if level { t.output_rise } else { t.output_fall })
        };
        let (from, to) = t.slew_window(output_edge);
        let mut points = Vec::new();
        for &slew in self.sweep.slews_ps {
            for &load_ff in self.sweep.loads_ff {
                points.push(Stimulus {
                    input,
                    output,
                    high,
                    high_apart: false,
                    input_edge,
                    output_edge,
                    ramp_ps: t.ramp_ps(slew, input_edge)?,
                    load_ff,
                    pull: Some(Pull {
                        to_supply: !level,
                        release,
                    }),
                    also_loaded: &[],
                    input_v: percent(if input_rises {
                        t.input_rise
                    } else {
                        t.input_fall
                    }),
                    output_v,
                    slew_from_v: percent(from),
                    slew_to_v: percent(to),
                });
            }
        }
        Ok(points)
    }
}

/// Every released state with the output at ground and then at the supply.
fn held<'p>(inputs: &[&'p str], t: &ThreeState<'p>) -> Vec<Held<'p>> {
    (0..t.released.len())
        .filter(|&mask| t.released[mask])
        .flat_map(|mask| {
            [false, true].map(|output_high| Held {
                output: t.output,
                high: high_inputs(inputs, mask),
                output_high,
            })
        })
        .collect()
}

/// Positive when the rising edge of the control makes the event, negative
/// when the falling edge does.
fn sense(control: &Control, release: bool) -> TimingSense {
    let mut rises = control
        .switches
        .iter()
        .map(|s| s.enables_on_rise != release);
    let first = rises.next().expect("a control switches");
    if rises.any(|r| r != first) {
        TimingSense::NonUnate
    } else if first {
        TimingSense::PositiveUnate
    } else {
        TimingSense::NegativeUnate
    }
}
