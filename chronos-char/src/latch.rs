//! Characterize a level-sensitive latch with one enable and one data pin,
//! and no asynchronous pin.
//!
//! The data-to-output tables are combinational measurements with the enable
//! held at the level that opens the latch.
//!
//! The enable-to-output tables come from captures on the opening edge of
//! the enable, on the bench of a flip-flop with the enable as its clock: the
//! initializing edge opens the latch to the first data level, the data
//! changes to the other level while the latch is closed, and the measured
//! edge opens it again. The data then holds, since an open latch follows it.
//!
//! The setup and hold tables come from the search in [`super::search`]
//! against the closing edge, with the closing edge as the bench's active
//! edge: the latch rests open at the first data level, the data moves at a
//! margin from the measured closing edge, and the latch stays closed after
//! it. A trial passes when the output ends within 5 % of the supply at the
//! rail of the level the data holds at the closing edge. That is judged by
//! the level alone, as a recovery or removal trial is: the output follows
//! the data while the latch is open, so a delay from the closing edge says
//! nothing about the capture. The settled reference moves the data a
//! settled margin before the closing edge and returns it a settled margin
//! after. An output that ends at the returned level shows a latch that
//! stays transparent, which is [`Error::Transparent`].

use super::flop::{
    arc_type, captured, captured_ok, check_type, kept, named_pin, run, state_outputs, Bench, Point,
    Trial,
};
use super::write;
use super::{
    groups, identifier, other, Check, Constraint, Error, Item, Job, Measurement, Report, Timing,
};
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
    /// Each output pin and whether it inverts the state.
    pub outputs: Vec<(&'a str, bool)>,
}

/// Read the latch of a cell with a `latch` group: its enable and data pins
/// and the outputs that show its state.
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
    if latch.clear.is_some() || latch.preset.is_some() {
        return Err(Error::Invalid(format!(
            "expected a latch without clear or preset in {}",
            cell.name
        )));
    }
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
    if inputs.len() != 2
        || !inputs.contains(&enable)
        || !inputs.contains(&data)
        || enable == data
        || outputs.is_empty()
        || cell.pins.iter().any(|pin| !pin.timing.is_empty())
    {
        return Err(Error::Invalid(format!(
            "expected a table-free skeleton of a latch with one enable and one data input for {}",
            cell.name
        )));
    }
    let outputs = state_outputs(cell, "latch", &latch.variable1, &latch.variable2, outputs)?;
    Ok(Latch {
        enable,
        opening,
        data,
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
    // The enable rests at the level that opens the latch wherever the data
    // switches.
    let transparent: &[&str] = if latch.opening == Rise {
        &[latch.enable]
    } else {
        &[]
    };
    let mut caps = BTreeMap::new();
    let mut timings = Vec::new();

    // Data-to-output tables with the latch open: the data switches alone,
    // and its charge over the grid is its capacitance.
    for &(output, inverting) in &latch.outputs {
        let points = job.grid(latch.data, output, transparent, !inverting)?;
        let mut timing = Timing {
            pin: output,
            related: latch.data,
            sense: if inverting {
                TimingSense::NegativeUnate
            } else {
                TimingSense::PositiveUnate
            },
            timing_type: "combinational",
            values: Vec::new(),
        };
        for value in job.simulated(latch.data, output, &points)? {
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
    for &(output, inverting) in &latch.outputs {
        let mut timing = Timing {
            pin: output,
            related: latch.enable,
            sense: TimingSense::NonUnate,
            timing_type: arc_type(latch.opening),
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
                        output,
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
                            "{}/{output} {output_edge}: the output did not reach the level of the \
                             data when the enable opened it",
                            cell.name
                        )));
                    }
                    let (Some(delay_ps), Some(slew_ps)) = (outcome.delay_ps, outcome.slew_ps)
                    else {
                        return Err(Error::Measurement(format!(
                            "{}/{output} {output_edge}: the output did not switch when the enable \
                             opened it",
                            cell.name
                        )));
                    };
                    let slew_ps = slew_ps / t.slew.derate;
                    if !delay_ps.is_finite() || !slew_ps.is_finite() || slew_ps <= 0.0 {
                        return Err(Error::Measurement(format!(
                            "{}/{output} {output_edge}: delay {delay_ps} ps, slew {slew_ps} ps",
                            cell.name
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

    // Setup and hold tables against the closing edge, searched on the first
    // output at the smallest load of the sweep and judged by the level
    // alone.
    let closing = other(latch.opening);
    let (observed, inverting) = latch.outputs[0];
    let load_ff = sweep.loads_ff[0];
    let mut constraints = Vec::new();
    for check in [Check::Setup, Check::Hold] {
        let (mut rise, mut fall) = (Vec::new(), Vec::new());
        for edge in [Rise, Fall] {
            let values = if edge == Rise { &mut rise } else { &mut fall };
            // The constrained transition leaves the first data level in a
            // setup trial and returns to it in a hold trial.
            let data_high = match check {
                Check::Setup => edge == Fall,
                Check::Hold => edge == Rise,
                _ => unreachable!("a data check"),
            };
            for &enable_slew in sweep.slews_ps {
                let enable_ramp_ps = t.ramp_ps(enable_slew, closing)?;
                for &data_slew in sweep.slews_ps {
                    let point = Point {
                        bench: Bench {
                            clock: latch.enable,
                            data: latch.data,
                            output: observed,
                            clock_edge: closing,
                            clock_ramp_ps: enable_ramp_ps,
                            clock_return_ramp_ps: enable_ramp_ps,
                            data_ramp_ps: t.ramp_ps(data_slew, edge)?,
                            load_ff,
                            reset: None,
                        },
                        pin: latch.data,
                        edge,
                        clock_slew_ps: enable_slew,
                        data_slew_ps: data_slew,
                        data_high,
                        output_edge: captured(data_high, inverting),
                    };
                    // The reference moves the data before the closing edge
                    // and returns it after. The output must end at the
                    // level the edge captured; ending at the returned level
                    // is a latch that stays transparent.
                    let reference = point.capture(job, Trial::Settled)?;
                    if !captured_ok(&reference, point.output_edge, voltage) {
                        if kept(&reference, point.output_edge, voltage) {
                            return Err(Error::Transparent {
                                cell: cell.name.clone(),
                                pin: observed.to_string(),
                            });
                        }
                        return Err(Error::Measurement(format!(
                            "{}/{observed} {}: the output did not hold the level the closing edge \
                             captured with the data settled",
                            cell.name, point.output_edge
                        )));
                    }
                    values.push(point.search(
                        job,
                        check,
                        |outcome| captured_ok(outcome, point.output_edge, voltage),
                        report,
                    )?);
                }
            }
        }
        constraints.push(Constraint {
            pin: latch.data,
            related: latch.enable,
            timing_type: check_type(check, closing),
            rise: Some(rise),
            fall: Some(fall),
        });
    }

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
