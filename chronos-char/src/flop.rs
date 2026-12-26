//! Characterize an edge-triggered flip-flop with one clock and one data pin.
//!
//! The clock-to-output tables come from captures with the data settled on
//! both sides of the measured edge. The setup and hold tables come from the
//! search in [`super::search`], one threshold per data edge and pair of
//! slews, judged by the criterion [`SetupHold`](super::SetupHold) states:
//! the output ends at the rail opposite to its start within
//! [`CAPTURE_TOLERANCE`] of the supply, and its clock-to-output delay is
//! within the stated fraction of the delay of the same stimulus with the
//! data settled. The two searches see the same stimulus except for the
//! margin of the constrained transition, so neither depends on the other.

use super::search::{self, Missing, SearchError};
use super::write;
use super::{
    constraint_name, groups, identifier, Capture, Check, Constraint, Error, Item, Job, Measurement,
    Outcome, Report, SearchReport, Timing,
};
use chronos::liberty::{Cell, Direction, Expr, FlipFlop, Group, TimingSense};
use chronos::sta::Transition::{self, Fall, Rise};
use std::collections::BTreeMap;

/// The output of a capture must end within this fraction of the supply of
/// the rail it should hold.
const CAPTURE_TOLERANCE: f64 = 0.05;

/// The flip-flop a skeleton cell describes.
pub(crate) struct Flop<'a> {
    pub clock: &'a str,
    /// The clock edge that captures.
    pub edge: Transition,
    pub data: &'a str,
    /// Each output pin and whether it inverts the state.
    pub outputs: Vec<(&'a str, bool)>,
}

/// The `timing_type` of the clock-to-output arc of a flip-flop clocked on
/// `edge`.
fn arc_type(edge: Transition) -> &'static str {
    match edge {
        Rise => "rising_edge",
        Fall => "falling_edge",
    }
}

/// The `timing_type` of a check of a flip-flop clocked on `edge`.
fn check_type(check: Check, edge: Transition) -> &'static str {
    match (check, edge) {
        (Check::Setup, Rise) => "setup_rising",
        (Check::Setup, Fall) => "setup_falling",
        (Check::Hold, Rise) => "hold_rising",
        (Check::Hold, Fall) => "hold_falling",
    }
}

/// Read the flip-flop of a cell with an `ff` group: its clock and data pins
/// and the outputs that show its state.
pub(crate) fn plan<'a>(cell: &'a Cell, group: &Group, ff: &'a FlipFlop) -> Result<Flop<'a>, Error> {
    for item in &group.items {
        if let Item::Group(child) = item {
            if !matches!(child.name, "pin" | "pg_pin" | "ff") {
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
    if ff.clocked_on_also.is_some() || ff.clear.is_some() || ff.preset.is_some() {
        return Err(Error::Invalid(format!(
            "expected a single-stage flip-flop without clear or preset in {}",
            cell.name
        )));
    }
    let (clock, edge) = match &ff.clocked_on {
        Expr::Var(pin) => Some((pin.as_str(), Rise)),
        Expr::Not(inner) => match &**inner {
            Expr::Var(pin) => Some((pin.as_str(), Fall)),
            _ => None,
        },
        _ => None,
    }
    .ok_or_else(|| {
        Error::Invalid(format!(
            "expected clocked_on of {} to name one clock pin",
            cell.name
        ))
    })?;
    let Expr::Var(data) = &ff.next_state else {
        return Err(Error::Invalid(format!(
            "expected next_state of {} to name one data pin",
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
        || !inputs.contains(&clock)
        || !inputs.contains(&data)
        || clock == data
        || outputs.is_empty()
        || cell.pins.iter().any(|pin| !pin.timing.is_empty())
    {
        return Err(Error::Invalid(format!(
            "expected a table-free skeleton of a flip-flop with one clock and one data input for {}",
            cell.name
        )));
    }
    let outputs = outputs
        .into_iter()
        .map(|pin| {
            let inverting = pin
                .function
                .as_ref()
                .filter(|f| {
                    f.all_variables(&|name: &str| name == ff.variable1 || name == ff.variable2)
                })
                .map(|f| !f.eval(&|name: &str| Some(name == ff.variable1)))
                .ok_or_else(|| {
                    Error::Invalid(format!(
                        "expected a function of the ff state for {}/{}",
                        cell.name, pin.name
                    ))
                })?;
            Ok((pin.name.as_str(), inverting))
        })
        .collect::<Result<_, Error>>()?;
    Ok(Flop {
        clock,
        edge,
        data,
        outputs,
    })
}

/// The crossings of the initializing active clock edge, of the inactive edge
/// that follows it half a settled time later, and of the measured active
/// edge. The initializing edge precedes the earliest data transition by at
/// least `settled_ps`, so the inactive edge does too, by half as much.
fn timeline(settled_ps: f64, clock_ramp_ps: f64) -> [f64; 3] {
    let init = 10.0 + clock_ramp_ps;
    [
        init,
        init + settled_ps / 2.0,
        init + settled_ps + settled_ps + clock_ramp_ps,
    ]
}

/// The output edge of a capture whose data starts at `data_high`, seen on an
/// output that inverts the state when `inverting`.
fn captured(data_high: bool, inverting: bool) -> Transition {
    if !data_high != inverting {
        Rise
    } else {
        Fall
    }
}

/// What stays the same across the captures of one table point: the pins, the
/// clock and the ramps.
struct Bench<'a> {
    clock: &'a str,
    data: &'a str,
    output: &'a str,
    clock_edge: Transition,
    clock_at_ps: [f64; 3],
    clock_ramp_ps: f64,
    data_ramp_ps: f64,
    load_ff: f64,
}

impl Bench<'_> {
    fn capture(
        &self,
        job: &Job<'_>,
        output_edge: Transition,
        data_high: bool,
        data_at_ps: [f64; 2],
    ) -> Capture<'_> {
        let t = job.thresholds;
        let volts = |percent: f64| percent * job.sweep.corner.voltage / 100.0;
        let (slew_from, slew_to) = t.slew_window(output_edge);
        Capture {
            clock: self.clock,
            data: self.data,
            output: self.output,
            clock_edge: self.clock_edge,
            output_edge,
            clock_at_ps: self.clock_at_ps,
            data_high,
            data_at_ps,
            clock_ramp_ps: self.clock_ramp_ps,
            data_ramp_ps: self.data_ramp_ps,
            load_ff: self.load_ff,
            rise_v: volts(t.input_rise),
            fall_v: volts(t.input_fall),
            output_v: volts(if output_edge == Rise {
                t.output_rise
            } else {
                t.output_fall
            }),
            slew_from_v: volts(slew_from),
            slew_to_v: volts(slew_to),
        }
    }
}

/// Run one capture and return its outcome.
fn run(job: &Job<'_>, capture: &Capture<'_>) -> Result<Outcome, Error> {
    let outcomes =
        job.simulator
            .capture(job.cell, job.sweep.corner, std::slice::from_ref(capture))?;
    match outcomes.as_slice() {
        [outcome] => Ok(*outcome),
        _ => Err(Error::Measurement(format!(
            "{} {:?}: expected one outcome, got {}",
            job.cell.name,
            capture,
            outcomes.len()
        ))),
    }
}

/// Whether a capture took: the output ended at the rail its edge goes to.
fn captured_ok(outcome: &Outcome, output_edge: Transition, voltage: f64) -> bool {
    let rail = if output_edge == Rise { voltage } else { 0.0 };
    (outcome.final_v - rail).abs() <= CAPTURE_TOLERANCE * voltage
}

/// Whether a trial passes the criterion against the settled delay.
fn passes(
    outcome: &Outcome,
    output_edge: Transition,
    settled_ps: f64,
    degradation: f64,
    voltage: f64,
) -> bool {
    captured_ok(outcome, output_edge, voltage)
        && outcome
            .delay_ps
            .is_some_and(|delay| delay <= (1.0 + degradation) * settled_ps)
}

/// Write the tables of one flip-flop and record what its searches took.
pub(crate) fn characterize(
    job: &Job<'_>,
    group: &Group,
    ff: &FlipFlop,
    text: &mut String,
    report: &mut Report,
) -> Result<(), Error> {
    let cell = job.cell;
    let flop = plan(cell, group, ff)?;
    let sweep = job.sweep;
    let settings = &sweep.setup_hold;
    let voltage = sweep.corner.voltage;

    // Clock-to-output tables. The data settles on both sides of the measured
    // edge and switches with the clock's slew.
    let mut caps = BTreeMap::new();
    let mut timings = Vec::new();
    for &(output, inverting) in &flop.outputs {
        let mut timing = Timing {
            pin: output,
            related: flop.clock,
            sense: TimingSense::NonUnate,
            timing_type: arc_type(flop.edge),
            values: Vec::new(),
        };
        for &clock_slew in sweep.slews_ps {
            let clock_ramp_ps = job.thresholds.ramp_ps(clock_slew, flop.edge)?;
            let clock_at_ps = timeline(settings.settled_ps, clock_ramp_ps);
            let measured = clock_at_ps[2];
            for &load_ff in sweep.loads_ff {
                for output_edge in [Rise, Fall] {
                    let data_high = (output_edge == Fall) != inverting;
                    let data_ramp_ps = job
                        .thresholds
                        .ramp_ps(clock_slew, if data_high { Fall } else { Rise })?;
                    let bench = Bench {
                        clock: flop.clock,
                        data: flop.data,
                        output,
                        clock_edge: flop.edge,
                        clock_at_ps,
                        clock_ramp_ps,
                        data_ramp_ps,
                        load_ff,
                    };
                    let capture = bench.capture(
                        job,
                        output_edge,
                        data_high,
                        [
                            measured - settings.settled_ps,
                            measured + settings.settled_ps,
                        ],
                    );
                    let outcome = run(job, &capture)?;
                    if !captured_ok(&outcome, output_edge, voltage) {
                        return Err(Error::Measurement(format!(
                            "{}/{output} {output_edge}: the output did not hold the captured level \
                             with the data settled",
                            cell.name
                        )));
                    }
                    let (Some(delay_ps), Some(slew_ps)) = (outcome.delay_ps, outcome.slew_ps)
                    else {
                        return Err(Error::Measurement(format!(
                            "{}/{output} {output_edge}: the output did not switch with the data settled",
                            cell.name
                        )));
                    };
                    let slew_ps = slew_ps / job.thresholds.slew.derate;
                    if !delay_ps.is_finite() || !slew_ps.is_finite() || slew_ps <= 0.0 {
                        return Err(Error::Measurement(format!(
                            "{}/{output} {output_edge}: delay {delay_ps} ps, slew {slew_ps} ps",
                            cell.name
                        )));
                    }
                    for (pin, charge) in [
                        (flop.clock, outcome.clock_charge_fc),
                        (flop.data, outcome.data_charge_fc),
                    ] {
                        let cap = charge.abs() / voltage;
                        if !cap.is_finite() {
                            return Err(Error::Measurement(format!(
                                "{}/{}: input charge {charge} fC",
                                cell.name, pin
                            )));
                        }
                        let max: &mut f64 = caps.entry(pin).or_insert(cap);
                        *max = max.max(cap);
                    }
                    timing.values.push(Measurement {
                        delay_ps,
                        slew_ps,
                        charge_fc: 0.0,
                    });
                }
            }
        }
        timings.push(timing);
    }

    // Setup and hold tables, searched over the first output at the smallest
    // load of the sweep.
    let (observed, inverting) = flop.outputs[0];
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
            };
            let output_edge = captured(data_high, inverting);
            for &clock_slew in sweep.slews_ps {
                let clock_ramp_ps = job.thresholds.ramp_ps(clock_slew, flop.edge)?;
                let clock_at_ps = timeline(settings.settled_ps, clock_ramp_ps);
                for &data_slew in sweep.slews_ps {
                    let bench = Bench {
                        clock: flop.clock,
                        data: flop.data,
                        output: observed,
                        clock_edge: flop.edge,
                        clock_at_ps,
                        clock_ramp_ps,
                        data_ramp_ps: job.thresholds.ramp_ps(data_slew, edge)?,
                        load_ff: sweep.loads_ff[0],
                    };
                    let data_at = |margin| match check {
                        Check::Setup => [
                            clock_at_ps[2] - margin,
                            clock_at_ps[2] + settings.settled_ps,
                        ],
                        Check::Hold => [
                            clock_at_ps[2] - settings.settled_ps,
                            clock_at_ps[2] + margin,
                        ],
                    };
                    let reference = run(
                        job,
                        &bench.capture(job, output_edge, data_high, data_at(settings.settled_ps)),
                    )?;
                    let settled_ps = match reference.delay_ps {
                        Some(delay) if captured_ok(&reference, output_edge, voltage) => delay,
                        _ => {
                            return Err(Error::Measurement(format!(
                                "{}/{observed} {output_edge}: the {} {} capture with the \
                                 data settled did not take",
                                cell.name,
                                check,
                                constraint_name(edge)
                            )));
                        }
                    };
                    let trial = |margin| {
                        let capture = bench.capture(job, output_edge, data_high, data_at(margin));
                        let outcome = run(job, &capture)?;
                        Ok(passes(
                            &outcome,
                            output_edge,
                            settled_ps,
                            settings.degradation,
                            voltage,
                        ))
                    };
                    let no_bracket = |missing| Error::NoBracket {
                        cell: cell.name.clone(),
                        pin: flop.data.to_string(),
                        check,
                        edge,
                        clock_slew_ps: clock_slew,
                        data_slew_ps: data_slew,
                        missing,
                        limit_ps: settings.limits.limit_ps,
                    };
                    let found = search::find(&settings.limits, trial).map_err(|e| match e {
                        SearchError::InvalidLimits => {
                            Error::Invalid("setup and hold search".into())
                        }
                        SearchError::Trial(e) => e,
                        SearchError::NoPass { .. } => no_bracket(Missing::Pass),
                        SearchError::NoFail { .. } => no_bracket(Missing::Fail),
                    })?;
                    values.push(found.passing_ps);
                    report.searches.push(SearchReport {
                        cell: cell.name.clone(),
                        pin: flop.data.to_string(),
                        check,
                        edge,
                        clock_slew_ps: clock_slew,
                        data_slew_ps: data_slew,
                        margin_ps: found.passing_ps,
                        runs: found.trials + 1,
                    });
                }
            }
        }
        constraints.push(Constraint {
            pin: flop.data,
            related: flop.clock,
            timing_type: check_type(check, flop.edge),
            rise,
            fall,
        });
    }
    write::cell(
        text,
        cell,
        group,
        groups(&group.items, "ff").next(),
        sweep,
        write::Tables {
            caps,
            timings,
            constraints,
        },
    );
    Ok(())
}
