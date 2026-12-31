//! Characterize a level-sensitive latch with one enable and one data pin,
//! and up to one asynchronous clear and one preset pin.
//!
//! The data-to-output tables are combinational measurements with the enable
//! held at the level that opens the latch and the asynchronous pins at
//! their inactive levels.
//!
//! The enable-to-output tables come from the delay-table sweep shared with
//! [`super::flop`], on the opening edge of the enable, on the bench of a
//! flip-flop with the enable as its clock: the initializing edge opens the
//! latch to the first data level, the data changes to the other level while
//! the latch is closed, and the measured edge opens it again. The data then
//! holds, since an open latch follows it.
//!
//! The setup and hold tables come from the sweep shared with
//! [`super::flop`], against the closing edge, with the closing edge as the
//! bench's active edge: the latch rests open at the first data level, the
//! data moves at a margin from the measured closing edge, and the latch
//! stays closed after it. A trial passes when the output ends within 5 %
//! of the supply at the rail of the level the data holds at the closing
//! edge. That is judged by the level alone, as a recovery or removal trial
//! is: the output follows the data while the latch is open, so a delay from
//! the closing edge says nothing about the capture. The settled reference
//! moves the data a settled margin before the closing edge and returns it a
//! settled margin after. An output that ends at the returned level shows a
//! latch that stays transparent, which is [`Error::Transparent`].
//!
//! A clear or preset pin takes the tables a flip-flop gives one, with the
//! enable in place of the clock. Each pin's assertion is measured with the
//! latch closed. Recovery and removal are measured against the closing
//! edge. With both pins asserted the declared output levels must hold
//! with the latch open and closed, for either data level.
//!
//! The power comes from the same decks as a flip-flop's, with the enable
//! as their clock and its opening edge as the active one. An open latch
//! stores its data, so a resting state with the enable at its open level
//! and the asynchronous pins inactive has the bit equal to the data, and a
//! resting state with a pin asserted has the bit at the reset state at
//! either data level, open or closed: six resting states without a pin, ten
//! with one and eighteen with both. The hold deck opens and
//! closes the latch on the stored bit, and the step deck opens it onto the
//! other bit, as the enable-to-output sweep does. The enable pin's groups
//! hold the energy of the opening and the closing edge of each stored bit,
//! the output groups the share of an opening edge that changes the output,
//! and a group related to the data pin an output's equal share of the
//! energy of the data through the open latch. That energy is the whole
//! cell's with every output loaded: the runs of the data-to-output tables
//! serve a latch with one output, and further runs one with several.
//! The data, clear and preset pins take the groups a flip-flop gives them,
//! for the edges that move neither the bit nor an output, and the enable pin
//! takes such groups for its edges while a clear or preset is asserted.
//! Outputs that switch on a clear or preset share the pulse energy, with
//! the enable open or closed. On release the other asserted pin, or the
//! data of an open latch, can switch an output again.
//! A simulator that measures no resting state gets the timing tables alone.

use super::flop::{
    assertion_tables, both_asserted, captured, captured_ok, delay_tables, hold_and_step, kept,
    named_pin, pulse_powers, recovery_removal_tables, resets, rest_condition, setup_hold_tables,
    state_outputs, term, Bench, Data, Output, Pins, ResetPin, Resets, Trial,
};
use super::write;
use super::{
    groups, internal_energy, other, partition_pins, validate_cell, Error, Job, Leakage,
    Measurement, Power, Report, Rest, Stimulus, Timing,
};
use chronos::liberty::{Cell, Expr, Group, Latch as LibertyLatch, TimingSense};
use chronos::sta::Transition::{self, Fall, Rise};
use std::collections::BTreeMap;

/// The latch a skeleton cell describes.
pub(crate) struct Latch<'a> {
    pub enable: &'a str,
    /// The edge of the enable that opens the latch: a rise when the latch
    /// is open while the enable is high, a fall when it is open while the
    /// enable is low.
    pub opening: Transition,
    pub data: &'a str,
    /// The asynchronous clear and preset pins.
    pub resets: Resets<'a>,
    /// Each output pin, with its function and whether it inverts the state.
    pub outputs: Vec<Output<'a>>,
}

/// Read the latch of a cell with a `latch` group: its enable and data pins,
/// its clear and preset pins and the outputs that show its state.
pub(crate) fn plan<'a>(
    cell: &'a Cell,
    group: &Group,
    latch: &'a LibertyLatch,
) -> Result<Latch<'a>, Error> {
    validate_cell(cell, group, Some("latch"))?;
    if latch.enable_also.is_some() {
        return Err(Error::Invalid(format!(
            "unsupported enable_also in {}",
            cell.name
        )));
    }
    let resets = resets(
        cell,
        latch.clear.as_ref(),
        latch.preset.as_ref(),
        latch.clear_preset_var1,
        latch.clear_preset_var2,
    )?;
    // The latch is open while the enable expression holds.
    let Some((enable, inverted)) = latch.enable.as_ref().and_then(named_pin) else {
        return Err(Error::Invalid(format!(
            "expected enable of {} to name one enable pin",
            cell.name
        )));
    };
    let opening = if inverted { Fall } else { Rise };
    let Some(Expr::Var(data)) = latch.data_in.as_ref() else {
        return Err(Error::Invalid(format!(
            "expected data_in of {} to name one data pin",
            cell.name
        )));
    };
    let data = data.as_str();
    let (inputs, outputs) = partition_pins(cell)?;
    if inputs.len() != 2 + resets.len()
        || !inputs.contains(&enable)
        || !inputs.contains(&data)
        || enable == data
        || resets
            .iter()
            .any(|reset| !inputs.contains(&reset.pin) || reset.pin == enable || reset.pin == data)
        || outputs.is_empty()
        || cell.pins.iter().any(|pin| !pin.timing.is_empty())
    {
        return Err(Error::Invalid(format!(
            "expected a table-free skeleton of a latch with one enable and one data input{} for {}",
            match resets.len() {
                0 => "",
                1 => " and its clear or preset pin",
                _ => " and its clear and preset pins",
            },
            cell.name
        )));
    }
    let outputs = state_outputs(
        cell,
        "latch",
        &latch.variable1,
        &latch.variable2,
        resets.both,
        outputs,
    )?;
    Ok(Latch {
        enable,
        opening,
        data,
        resets,
        outputs,
    })
}

/// Write the tables of one latch and record what its searches took.
pub(crate) fn characterize(
    job: &Job<'_>,
    group: &Group,
    model: &LibertyLatch,
    text: &mut String,
    report: &mut Report,
) -> Result<(), Error> {
    let cell = job.cell;
    let latch = plan(cell, group, model)?;
    let sweep = job.sweep;
    let voltage = sweep.corner.voltage;
    let closing = other(latch.opening);

    // The enable takes an edge and returns before the controls assert.
    // Returning from the opening edge leaves the latch closed, and
    // returning from the closing edge leaves it transparent to D.
    for first_edge in [latch.opening, closing] {
        both_asserted(
            job,
            latch.enable,
            first_edge,
            latch.data,
            &latch.resets,
            &latch.outputs,
        )?;
    }

    // The enable rests at the level that opens the latch wherever the data
    // switches, and an asynchronous pin at its inactive level.
    let mut transparent: Vec<&str> = if latch.opening == Rise {
        vec![latch.enable]
    } else {
        Vec::new()
    };
    transparent.extend(
        latch
            .resets
            .iter()
            .filter(|reset| !reset.active_high)
            .map(|reset| reset.pin),
    );
    let transparent: &[&str] = &transparent;
    let mut caps = BTreeMap::new();
    let mut timings = Vec::new();
    let mut through = None;

    // Data-to-output tables with the latch open: the data switches alone,
    // and its charge over the grid is its capacitance. The same runs give
    // the energy of the data through the open latch.
    for output in &latch.outputs {
        let mut points = job.grid(latch.data, output.pin, transparent, !output.inverting)?;
        // The supply charge of these runs is corrected by the leakage of
        // resting states, which drive the enable and the asynchronous pins
        // from sources of their own. So do these runs, or the current of a
        // pin tied high would stay in the energy of the data edge.
        for point in &mut points {
            point.high_apart = true;
        }
        let mut timing = Timing {
            pin: output.pin,
            related: latch.data,
            sense: if output.inverting {
                TimingSense::NegativeUnate
            } else {
                TimingSense::PositiveUnate
            },
            timing_type: "combinational",
            alone: None,
            values: Vec::new(),
        };
        let values = job.simulated(latch.data, output.pin, &points)?;
        for value in &values {
            let cap = value.charge_fc.abs() / voltage;
            let max: &mut f64 = caps.entry(latch.data).or_insert(cap);
            *max = max.max(cap);
        }
        timing.values.extend(values.iter().copied());
        timings.push(timing);
        through.get_or_insert(Through { points, values });
    }

    // Enable-to-output tables on the opening edge of the enable. The data
    // changed to the level the output goes to while the latch was closed,
    // with the enable's slew, and holds it.
    timings.extend(delay_tables(
        job,
        Pins {
            clock: latch.enable,
            data: latch.data,
            clock_edge: latch.opening,
        },
        &latch.outputs,
        Data::Stepped,
        &mut caps,
    )?);

    // Tables of each pin's assertion to each output, with the latch closed
    // after the initializing capture.
    for reset in latch.resets.iter() {
        timings.extend(assertion_tables(
            job,
            latch.enable,
            latch.opening,
            latch.data,
            &latch.outputs,
            reset,
        )?);
    }

    // Setup and hold tables against the closing edge, searched on the first
    // output at the smallest load of the sweep and judged by the level
    // alone.
    let first_search = report.searches.len();
    let (observed, load_ff) = (&latch.outputs[0], sweep.loads_ff[0]);
    let mut constraints = setup_hold_tables(
        job,
        latch.enable,
        latch.data,
        closing,
        (observed.pin, observed.inverting),
        None,
        |check, point| {
            // The reference moves the data before the closing edge and
            // returns it after. The output must end at the level the edge
            // captured; ending at the returned level is a latch that stays
            // transparent.
            let reference = point.capture(job, Trial::Settled)?;
            if !captured_ok(&reference, point.output_edge, voltage) {
                if kept(&reference, point.output_edge, voltage) {
                    return Err(Error::Transparent {
                        cell: cell.name.clone(),
                        pin: observed.pin.to_string(),
                    });
                }
                return Err(Error::Measurement(format!(
                    "{}/{} {}: the output did not hold the level the closing edge \
                     captured with the data settled",
                    cell.name, observed.pin, point.output_edge
                )));
            }
            point.search(
                job,
                check,
                |outcome| captured_ok(outcome, point.output_edge, voltage),
                report,
            )
        },
    )?;

    // Recovery and removal tables of each asynchronous pin against the
    // closing edge, over the enable slews and its release slews.
    constraints.extend(recovery_removal_tables(
        job,
        latch.enable,
        latch.data,
        closing,
        &latch.resets,
        observed,
        load_ff,
        &mut caps,
        report,
    )?);

    // The file writes constraints by pin, in skeleton order.
    report.searches[first_search..].sort_by_key(|s| cell.pins.iter().position(|p| p.name == s.pin));

    let through = through.expect("a latch has an output");
    let (leakage, powers) = power(job, &latch, model, &through)?;
    constraints.push(super::pulse::table(
        job,
        Pins {
            clock: latch.enable,
            data: latch.data,
            clock_edge: latch.opening,
        },
        observed,
        Some(super::pulse::Isolation {
            hold: &constraints[1],
            through: &through.values,
        }),
        &mut report.pulse_widths,
    )?);
    write::cell(
        text,
        cell,
        group,
        groups(&group.items, "latch").next(),
        sweep,
        write::Tables {
            caps,
            timings,
            constraints,
            leakage,
            powers,
        },
    );
    Ok(())
}

/// The data-to-output sweep of the first output with its readings, for the
/// energy of the data through the open latch.
struct Through<'b> {
    points: Vec<Stimulus<'b>>,
    values: Vec<Measurement>,
}

/// The current a latch draws at rest, by the physical level of its enable,
/// the level of its data and its stored bit, with the asynchronous pins
/// inactive. An open latch stores its data, so an entry with the enable at
/// the level that opens it and the bit unequal to the data is never read.
type Current = [[[f64; 2]; 2]; 2];

/// The energy of the enable edges at one grid point, by stored bit.
struct Edges {
    /// The opening edge with the output unchanged.
    opening: [f64; 2],
    /// The closing edge with the output unchanged.
    closing: [f64; 2],
    /// Each output's share of the additional energy of an opening edge
    /// that changes the output.
    capture: [f64; 2],
}

/// Measure the leakage of each realizable resting state and the energy of
/// the enable edges at every grid point, and state the power groups: on
/// the data's related groups each output's share of the energy of a data
/// transition, over the sweep in `through`.
fn power<'a>(
    job: &Job<'_>,
    latch: &'a Latch<'a>,
    model: &LibertyLatch,
    through: &Through<'_>,
) -> Result<(Option<Leakage>, Vec<Power<'a>>), Error> {
    let cell = job.cell;
    let sweep = job.sweep;
    let t = job.thresholds;
    let volts = sweep.corner.voltage;
    let (opening, closing) = (latch.opening, other(latch.opening));
    // The index of the enable level that opens the latch, and of the one
    // that closes it.
    let open = usize::from(opening == Rise);
    let closed = 1 - open;
    // The asynchronous pins in the order the cell declares them, as the
    // conditions name the inputs.
    let mut pins: Vec<&ResetPin<'a>> = latch.resets.iter().collect();
    pins.sort_by_key(|reset| {
        cell.pins
            .iter()
            .position(|pin| pin.name == reset.pin)
            .expect("a declared pin")
    });
    let inactive: Vec<(&str, bool)> = pins
        .iter()
        .map(|reset| (reset.pin, !reset.active_high))
        .collect();
    // The levels of the pins with each set of them asserted by name: one
    // pin alone, forcing its reset state, or both, forcing the state the
    // group states.
    let asserted = |asserting: &[&str]| -> Vec<(&'a str, bool)> {
        pins.iter()
            .map(|reset| {
                (
                    reset.pin,
                    if asserting.contains(&reset.pin) {
                        reset.active_high
                    } else {
                        !reset.active_high
                    },
                )
            })
            .collect()
    };
    let (enable_ramp_ps, data_ramp_ps) = (
        t.ramp_ps(sweep.slews_ps[0], opening)?,
        t.ramp_ps(sweep.slews_ps[0], Rise)?,
    );

    // Every realizable resting state: closed, the data and the bit are
    // free, and each pin asserted alone forces the bit to its reset state
    // and both to the level the group states for the first; open, the bit
    // is the data unless an asserted pin holds it against the data.
    let mut states = Vec::new();
    for enable_high in [false, true] {
        let is_open = usize::from(enable_high) == open;
        for data_high in [false, true] {
            for state_high in [false, true] {
                let mut rest = Rest {
                    clock: latch.enable,
                    clock_edge: opening,
                    data: latch.data,
                    clock_high: enable_high,
                    data_high,
                    state_high,
                    clock_ramp_ps: enable_ramp_ps,
                    data_ramp_ps,
                    resets: inactive.clone(),
                };
                if !is_open || data_high == state_high {
                    states.push(rest.clone());
                }
                for reset in pins.iter().filter(|reset| reset.state_high == state_high) {
                    rest.resets = asserted(&[reset.pin]);
                    states.push(rest.clone());
                }
                if latch
                    .resets
                    .both
                    .is_some_and(|(first, _)| first == state_high)
                {
                    let names: Vec<&str> = pins.iter().map(|reset| reset.pin).collect();
                    rest.resets = asserted(&names);
                    states.push(rest);
                }
            }
        }
    }
    let amperes = match job.resting(&states) {
        Ok(amperes) => amperes,
        // A simulator that measures no resting state still times the latch.
        Err(Error::RestingUnsupported) => return Ok((None, Vec::new())),
        Err(error) => return Err(error),
    };
    let mut current: Current = [[[0.0; 2]; 2]; 2];
    let mut leakage = Leakage {
        largest: amperes
            .iter()
            .copied()
            .reduce(f64::max)
            .expect("resting states")
            * volts,
        states: Vec::new(),
    };
    for (rest, &a) in states.iter().zip(&amperes) {
        if rest.resets == inactive {
            current[usize::from(rest.clock_high)][usize::from(rest.data_high)]
                [usize::from(rest.state_high)] = a;
        }
        leakage.states.push((
            rest_condition(cell, Some(&model.variable1), rest, None),
            a * volts,
        ));
    }

    // Subtract the leakage of the rest that follows the edge and the
    // combined capacitance of all rising outputs of a step.
    let energy = |supply_fc: f64, rest_ps: f64, amperes: f64, rising_load_ff: f64| {
        if !supply_fc.is_finite() || !rest_ps.is_finite() || rest_ps < 0.0 {
            return Err(Error::Measurement(format!(
                "{}/{}: supply charge {supply_fc} fC over a rest of {rest_ps} ps",
                cell.name, latch.enable
            )));
        }
        let energy = internal_energy(
            volts,
            supply_fc,
            [0.0, rest_ps],
            0.0,
            amperes,
            rising_load_ff > 0.0,
            rising_load_ff,
        );
        if energy.is_finite() {
            Ok(energy)
        } else {
            Err(Error::Measurement(format!(
                "{}/{}: enable energy {energy} fJ",
                cell.name, latch.enable
            )))
        }
    };
    let observed = &latch.outputs[0];
    let inverting = observed.inverting;
    let mut points = Vec::new();
    for &enable_slew in sweep.slews_ps {
        let opening_ramp_ps = t.ramp_ps(enable_slew, opening)?;
        let closing_ramp_ps = t.ramp_ps(enable_slew, closing)?;
        for &load_ff in sweep.loads_ff {
            let bench = |data_ramp_ps: f64| Bench {
                clock: latch.enable,
                data: latch.data,
                output: observed.pin,
                clock_edge: opening,
                clock_ramp_ps: opening_ramp_ps,
                clock_return_ramp_ps: closing_ramp_ps,
                data_ramp_ps,
                load_ff,
                reset: None,
            };
            let mut point = Edges {
                opening: [0.0; 2],
                closing: [0.0; 2],
                capture: [0.0; 2],
            };
            for q in [false, true] {
                let i = usize::from(q);
                let [hold, step] = hold_and_step(
                    job,
                    observed.pin,
                    inverting,
                    q,
                    bench,
                    (enable_slew, opening_ramp_ps),
                )?;
                // The hold rests open after the measured opening edge and
                // closed after the closing one, the data at the stored bit.
                point.opening[i] =
                    energy(hold.supply_fc[1], hold.rest_ps[1], current[open][i][i], 0.0)?;
                point.closing[i] = energy(
                    hold.supply_fc[0],
                    hold.rest_ps[0],
                    current[closed][i][i],
                    0.0,
                )?;
                // Every output switches with the state. The supply integral
                // belongs to the entire cell, even if several pins switch.
                let rising_outputs = latch
                    .outputs
                    .iter()
                    .filter(|output| captured(q, output.inverting) == Rise)
                    .count();
                // The step rests open onto the new bit, the data at it.
                let capture = energy(
                    step.supply_fc[1],
                    step.rest_ps[1],
                    current[open][1 - i][1 - i],
                    load_ff * rising_outputs as f64,
                )?;
                point.capture[i] = (capture - point.opening[i]) / latch.outputs.len() as f64;
                if !point.capture[i].is_finite() {
                    return Err(Error::Measurement(format!(
                        "{cell}/{} {}: invalid additional capture energy",
                        observed.pin,
                        captured(q, inverting),
                        cell = cell.name
                    )));
                }
            }
            points.push(point);
        }
    }

    let by = |f: &dyn Fn(&Edges) -> f64| points.iter().map(f).collect::<Vec<f64>>();
    let mut powers = Vec::new();
    // Each output's group related to the data holds its equal share of the
    // energy of the data through the open latch, over the data slews and
    // loads. One run's supply charge is the whole cell's, so with several
    // outputs it is measured with all of them loaded; the data-to-output
    // runs load one.
    let others: Vec<&str> = latch.outputs[1..].iter().map(|o| o.pin).collect();
    let loaded_values;
    let values = if others.is_empty() {
        &through.values
    } else {
        let loaded: Vec<Stimulus<'_>> = through
            .points
            .iter()
            .map(|p| Stimulus {
                also_loaded: &others,
                ..*p
            })
            .collect();
        loaded_values = job.simulated(latch.data, observed.pin, &loaded)?;
        &loaded_values
    };
    let mut shares: Vec<Power<'a>> = latch
        .outputs
        .iter()
        .map(|output| Power {
            pin: output.pin,
            related: latch.data,
            when: None,
            rise: None,
            fall: None,
        })
        .collect();
    for (i, (p, value)) in through.points.iter().zip(values).enumerate() {
        // The data rests low before a rise and high before a fall.
        let data_high = p.input_edge == Rise;
        let (before, after) = (usize::from(!data_high), usize::from(data_high));
        let rising_outputs = latch
            .outputs
            .iter()
            .filter(|output| captured(!data_high, output.inverting) == Rise)
            .count();
        // Less the leakage of the open rests and the loads that rise.
        let share = internal_energy(
            volts,
            value.supply_fc,
            value.rest_ps,
            current[open][before][before],
            current[open][after][after],
            rising_outputs > 0,
            p.load_ff * rising_outputs as f64,
        ) / latch.outputs.len() as f64;
        if !share.is_finite() {
            return Err(Error::Measurement(format!(
                "{} {:?}: internal energy {share} fJ",
                cell.name, p
            )));
        }
        for (output, power) in latch.outputs.iter().zip(&mut shares) {
            // The grid lists the rise and the fall of each point.
            power.keep_max(captured(!data_high, output.inverting), i / 2, share);
        }
    }
    powers.extend(shares);
    // The output groups related to the enable hold each output's share of
    // the opening edge that changes it. The edge already tells the old
    // bit, so a condition on it would have a consumer weigh the bit twice.
    for output in &latch.outputs {
        // The stored bit from which the output rises.
        let rising = usize::from(captured(false, output.inverting) != Rise);
        powers.push(Power {
            pin: output.pin,
            related: latch.enable,
            when: None,
            rise: Some(by(&|e| e.capture[rising])),
            fall: Some(by(&|e| e.capture[1 - rising])),
        });
    }
    // The enable groups hold the energy of both edges while the output
    // keeps its level, for each stored bit. They were measured with the
    // asynchronous pins inactive, so their conditions require it.
    for q in 0..2 {
        let (opened, shut) = (by(&|e| e.opening[q]), by(&|e| e.closing[q]));
        let (rise, fall) = if opening == Rise {
            (opened, shut)
        } else {
            (shut, opened)
        };
        let stored = if q == 0 {
            format!("!{}", model.variable1)
        } else {
            model.variable1.clone()
        };
        let mut condition: Vec<String> = inactive
            .iter()
            .map(|(pin, high)| term(pin, *high))
            .collect();
        condition.push(stored);
        powers.push(Power {
            pin: latch.enable,
            related: latch.enable,
            when: Some(condition.join("&")),
            rise: Some(rise),
            fall: Some(fall),
        });
    }
    // Isolated input edges, including reset edges that switch outputs.
    powers.extend(pulse_powers(
        job,
        &model.variable1,
        &latch.outputs,
        &pins,
        &states,
        &amperes,
    )?);
    Ok((Some(leakage), powers))
}
