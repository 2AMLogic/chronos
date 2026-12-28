//! Characterize a level-sensitive latch with one enable and one data pin,
//! and up to one asynchronous clear and one preset pin.
//!
//! The data-to-output tables are combinational measurements with the enable
//! held at the level that opens the latch and the asynchronous pins at
//! their inactive levels.
//!
//! The enable-to-output tables come from captures on the opening edge of
//! the enable, on the bench of a flip-flop with the enable as its clock: the
//! initializing edge opens the latch to the first data level, the data
//! changes to the other level while the latch is closed, and the measured
//! edge opens it again. The data then holds, since an open latch follows it.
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
//! enable in place of the clock and its closing edge in place of the
//! capturing edge: the assertion decks close the latch on the initializing
//! capture, and recovery and removal are measured against the closing edge.

use super::flop::{
    arc_type, assertion_tables, both_asserted, captured_ok, kept, named_pin,
    recovery_removal_tables, resets, run, setup_hold_tables, state_outputs, Bench, Output, Resets,
    Trial,
};
use super::write;
use super::{groups, identifier, other, Error, Item, Job, Measurement, Report, Timing};
use chronos::liberty::{Cell, Direction, Expr, Group, Latch as LibertyLatch, TimingSense};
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
    for item in &group.items {
        if let Item::Group(child) = item {
            if !matches!(child.name, "pin" | "pg_pin" | "latch") {
                return Err(Error::Invalid(format!(
                    "unsupported {} group in {}",
                    child.name, cell.name
                )));
            }
        }
    }
    if groups(&group.items, "pin").any(|p| {
        p.items
            .iter()
            .any(|item| matches!(item, Item::Attr(a) if a.name == "three_state"))
    }) {
        return Err(Error::Invalid(format!(
            "three-state output in {}",
            cell.name
        )));
    }
    identifier(&cell.name)?;
    // The writer emits no `pg_pin` groups, so a function of the supply pins
    // would name pins the library does not declare.
    if groups(&group.items, "latch").any(|g| {
        g.items
            .iter()
            .any(|item| matches!(item, Item::Attr(a) if a.name == "power_down_function"))
    }) {
        return Err(Error::Invalid(format!(
            "unsupported power_down_function in {}",
            cell.name
        )));
    }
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
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    for pin in &cell.pins {
        identifier(&pin.name)?;
        match pin.direction {
            Direction::Input => inputs.push(pin.name.as_str()),
            Direction::Output => outputs.push(pin),
            _ => return Err(Error::Invalid(format!("unsupported pin {}", pin.name))),
        }
    }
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
    let t = job.thresholds;
    let closing = other(latch.opening);

    // Both pins asserted together must give the outputs the levels the
    // group states for them.
    both_asserted(
        job,
        latch.enable,
        latch.opening,
        latch.data,
        &latch.resets,
        &latch.outputs,
    )?;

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

    // Data-to-output tables with the latch open: the data switches alone,
    // and its charge over the grid is its capacitance.
    for output in &latch.outputs {
        let points = job.grid(latch.data, output.pin, transparent, !output.inverting)?;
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
        for value in job.simulated(latch.data, output.pin, &points)? {
            let cap = value.charge_fc.abs() / voltage;
            let max: &mut f64 = caps.entry(latch.data).or_insert(cap);
            *max = max.max(cap);
            timing.values.push(value);
        }
        timings.push(timing);
    }

    // Enable-to-output tables on the opening edge of the enable. The data
    // changed to the level the output goes to while the latch was closed,
    // with the enable's slew, and holds it.
    for output in &latch.outputs {
        let inverting = output.inverting;
        let mut timing = Timing {
            pin: output.pin,
            related: latch.enable,
            sense: TimingSense::NonUnate,
            timing_type: arc_type(latch.opening),
            alone: None,
            values: Vec::new(),
        };
        for &enable_slew in sweep.slews_ps {
            let enable_ramp_ps = t.ramp_ps(enable_slew, latch.opening)?;
            for &load_ff in sweep.loads_ff {
                for output_edge in [Rise, Fall] {
                    let data_high = (output_edge == Fall) != inverting;
                    let bench = Bench {
                        clock: latch.enable,
                        data: latch.data,
                        output: output.pin,
                        clock_edge: latch.opening,
                        clock_ramp_ps: enable_ramp_ps,
                        clock_return_ramp_ps: enable_ramp_ps,
                        data_ramp_ps: t
                            .ramp_ps(enable_slew, if data_high { Fall } else { Rise })?,
                        load_ff,
                        reset: None,
                    };
                    let capture = bench.capture(job, output_edge, data_high, Trial::Step)?;
                    let outcome = run(job, &capture)?;
                    if !captured_ok(&outcome, output_edge, voltage) {
                        return Err(Error::Measurement(format!(
                            "{}/{} {output_edge}: the output did not reach the level of the \
                             data when the enable opened it",
                            cell.name, output.pin
                        )));
                    }
                    let (Some(delay_ps), Some(slew_ps)) = (outcome.delay_ps, outcome.slew_ps)
                    else {
                        return Err(Error::Measurement(format!(
                            "{}/{} {output_edge}: the output did not switch when the enable \
                             opened it",
                            cell.name, output.pin
                        )));
                    };
                    let slew_ps = slew_ps / t.slew.derate;
                    if !delay_ps.is_finite() || !slew_ps.is_finite() || slew_ps <= 0.0 {
                        return Err(Error::Measurement(format!(
                            "{}/{} {output_edge}: delay {delay_ps} ps, slew {slew_ps} ps",
                            cell.name, output.pin
                        )));
                    }
                    let cap = outcome.clock_charge_fc.abs() / voltage;
                    if !cap.is_finite() {
                        return Err(Error::Measurement(format!(
                            "{}/{}: input charge {} fC",
                            cell.name, latch.enable, outcome.clock_charge_fc
                        )));
                    }
                    let max: &mut f64 = caps.entry(latch.enable).or_insert(cap);
                    *max = max.max(cap);
                    timing.values.push(Measurement {
                        delay_ps,
                        slew_ps,
                        charge_fc: 0.0,
                        supply_fc: 0.0,
                        rest_ps: [0.0; 2],
                    });
                }
            }
        }
        timings.push(timing);
    }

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
            leakage: None,
            powers: Vec::new(),
        },
    );
    Ok(())
}
