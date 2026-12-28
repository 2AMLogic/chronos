//! Each stimulus and each capture has its own deck with one instance of the
//! subcircuit, so that nodes a model shares between instances, such as
//! `.global` ones, cannot couple two measurements. Decks go to ngspice on
//! stdin.

use super::flop::{at_rail, state_outputs};
use super::{
    identifier, other, Capture, Corner, Error, Measurement, Outcome, Reset, Rest, Simulator,
    Stimulus,
};
use chronos::liberty::{Cell, Direction};
use chronos::sta::Transition::{self, Fall, Rise};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::io::Write as _;
use std::process::{Command, Output, Stdio};

/// The lead-in before an input ramp, in ps, and the transient an operating
/// point is read over, in ps: ngspice takes no `.meas` on an `.op`
/// analysis, so a transient that starts at the operating point and changes
/// nothing stands in for it, in steps of a tenth of it.
const LEAD_IN_PS: f64 = 10.0;
const OPERATING_POINT_PS: f64 = 1.0;

/// The ngspice backend. Use only trusted SPICE input, including any files
/// referenced by `.include`. Subcircuit terminals are in Liberty pin order
/// followed by supply and ground. Each transient runs separately after a
/// listing-only invocation for the group of stimuli.
pub struct Ngspice<'a> {
    /// Model and subcircuit definitions, without a title, analyses or `.end`.
    pub source: &'a str,
    /// Maximum transient step in ps.
    pub step_ps: f64,
    /// Time to wait after the last ramp for the output to settle, in ps.
    pub settle_ps: f64,
    /// Time a sequential cell rests before the supply current of its state
    /// is read, in ps, beyond `settle_ps`. The current is averaged over
    /// the latter half of it: the current a cell draws after an edge takes
    /// long to settle to its resting value.
    pub rest_ps: f64,
}

impl<'a> Ngspice<'a> {
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            step_ps: 0.1,
            settle_ps: 500.0,
            rest_ps: 2000.0,
        }
    }

    fn deck_body(&self, cell: &Cell, corner: Corner, p: &Stimulus, prefix: &str) -> String {
        // Start at the DC operating point, with a short flat lead-in.
        let start = LEAD_IN_PS;
        let end = start + p.ramp_ps;
        let until = end + self.settle_ps;
        let step = self.step_ps.min(p.ramp_ps / 100.0);
        let (before, after) = if p.input_edge == Rise {
            (0.0, corner.voltage)
        } else {
            (corner.voltage, 0.0)
        };
        let supply = format!("{prefix}supply");
        let input = format!("{prefix}in");
        let output = format!("{prefix}out");
        let mut deck = format!(
            "chronos combinational characterization\n{}\n.temp {}\n.options reltol=1e-5\nV{prefix}dd {supply} 0 {}\n",
            self.source, corner.temperature, corner.voltage
        );
        writeln!(
            deck,
            "V{input} {input} 0 PWL(0 {before} {start}p {before} {end}p {after})"
        )
        .unwrap();
        if p.load_ff > 0.0 {
            writeln!(deck, "C{prefix}load {output} 0 {}f", p.load_ff).unwrap();
        }
        write!(deck, "X{prefix}cell").unwrap();
        for (j, pin) in cell.pins.iter().enumerate() {
            if pin.name == p.input {
                write!(deck, " {input}").unwrap();
            } else if pin.name == p.output {
                write!(deck, " {output}").unwrap();
            } else if pin.direction == Direction::Output {
                write!(deck, " {prefix}unused{j}").unwrap();
            } else if p.high.contains(&pin.name.as_str()) {
                write!(deck, " {supply}").unwrap();
            } else {
                deck.push_str(" 0");
            }
        }
        writeln!(deck, " {supply} 0 {}", cell.name).unwrap();
        let edge = p.output_edge;
        writeln!(
            deck,
            ".meas tran delay TRIG v({input}) VAL={} {}=1 TARG v({output}) VAL={} {edge}=1",
            p.input_v, p.input_edge, p.output_v
        )
        .unwrap();
        writeln!(
            deck,
            ".meas tran slew TRIG v({output}) VAL={} {edge}=1 TARG v({output}) VAL={} {edge}=1",
            p.slew_from_v, p.slew_to_v
        )
        .unwrap();
        writeln!(
            deck,
            ".meas tran charge INTEG i(V{input}) FROM=0 TO={until}p"
        )
        .unwrap();
        // The supply current is negative while the source delivers.
        writeln!(
            deck,
            ".meas tran supply INTEG i(V{prefix}dd) FROM=0 TO={until}p"
        )
        .unwrap();
        writeln!(deck, ".tran {step}p {until}p 0 {step}p").unwrap();
        deck
    }

    // One operating point: the inputs at their rails, no load, no stimulus.
    fn leakage_body(&self, cell: &Cell, corner: Corner, high: &[&str], prefix: &str) -> String {
        let supply = format!("{prefix}supply");
        let mut deck = format!(
            "chronos leakage characterization\n{}\n.temp {}\nV{prefix}dd {supply} 0 {}\n",
            self.source, corner.temperature, corner.voltage
        );
        write!(deck, "X{prefix}cell").unwrap();
        for (j, pin) in cell.pins.iter().enumerate() {
            if pin.direction == Direction::Output {
                write!(deck, " {prefix}unused{j}").unwrap();
            } else if high.contains(&pin.name.as_str()) {
                write!(deck, " {supply}").unwrap();
            } else {
                deck.push_str(" 0");
            }
        }
        writeln!(deck, " {supply} 0 {}", cell.name).unwrap();
        let until = OPERATING_POINT_PS;
        let step = until / 10.0;
        writeln!(
            deck,
            ".meas tran leakage AVG i(V{prefix}dd) FROM=0 TO={until}p\n.tran {step}p {until}p 0 {step}p"
        )
        .unwrap();
        deck
    }

    // One resting state of a sequential cell. The cell starts at its
    // operating point and an initializing capture stores `state_high`, as in
    // the capture decks. The clock then returns and, when the state rests
    // at the active level, captures the same bit again, so that the stored
    // bit is set wherever the clock rests. Last, the data takes its level:
    // the cell holds the stored bit against it. After the settling time the
    // cell rests `rest_ps`, and the supply current is averaged over the
    // latter half of that rest, by which time the charge an edge left on the
    // cell's nodes has returned to the supply.
    fn resting_body(
        &self,
        cell: &Cell,
        corner: Corner,
        r: &Rest<'_>,
        prefix: &str,
    ) -> Result<String, Error> {
        let volts = corner.voltage;
        // `spacing` is between ramp midpoints, so the longest ramp is added
        // to leave `settle_ps` between one ramp's end and the next's start.
        let spacing = self.settle_ps
            + r.clock_ramp_ps.max(if r.data_high == r.state_high {
                0.0
            } else {
                r.data_ramp_ps
            });
        let (inactive, active) = if r.clock_edge == Rise {
            (0.0, volts)
        } else {
            (volts, 0.0)
        };
        let level = |high| if high { volts } else { 0.0 };
        let (data_from, data_to) = (level(r.state_high), level(r.data_high));
        let init = LEAD_IN_PS + r.clock_ramp_ps / 2.0;
        let returned = init + spacing;
        let rest_active = r.clock_high == (r.clock_edge == Rise);
        let again = returned + spacing;
        let mut edges = vec![(0.0, inactive)];
        ramp(&mut edges, init, 0.5, inactive, active, r.clock_ramp_ps);
        ramp(&mut edges, returned, 0.5, active, inactive, r.clock_ramp_ps);
        if rest_active {
            ramp(&mut edges, again, 0.5, inactive, active, r.clock_ramp_ps);
        }
        let steps = data_from != data_to;
        let data_at = (if rest_active { again } else { returned }) + spacing;
        let mut transitions = vec![(0.0, data_from)];
        if steps {
            ramp(
                &mut transitions,
                data_at,
                0.5,
                data_from,
                data_to,
                r.data_ramp_ps,
            );
        }
        let last = if steps {
            data_at + r.data_ramp_ps / 2.0
        } else if rest_active {
            again + r.clock_ramp_ps / 2.0
        } else {
            returned + r.clock_ramp_ps / 2.0
        };
        let until = last + self.settle_ps + self.rest_ps;
        let mut step = self.step_ps.min(r.clock_ramp_ps / 100.0);
        if steps {
            step = step.min(r.data_ramp_ps / 100.0);
        }
        let supply = format!("{prefix}supply");
        let clock = format!("{prefix}ck");
        let data = format!("{prefix}d");
        let reset = format!("{prefix}rst");
        let mut deck = format!(
            "chronos resting-state characterization\n{}\n.temp {}\nV{prefix}dd {supply} 0 {volts}\n",
            self.source, corner.temperature
        );
        writeln!(
            deck,
            "V{clock} {clock} 0 PWL({})\nV{data} {data} 0 PWL({})",
            pwl(&clock, &edges)?,
            pwl(&data, &transitions)?
        )
        .unwrap();
        if let Some((_, high)) = r.reset {
            writeln!(deck, "V{reset} {reset} 0 {}", level(high)).unwrap();
        }
        let mut outputs = Vec::new();
        write!(deck, "X{prefix}cell").unwrap();
        for (j, pin) in cell.pins.iter().enumerate() {
            if pin.name == r.clock {
                write!(deck, " {clock}").unwrap();
            } else if pin.name == r.data {
                write!(deck, " {data}").unwrap();
            } else if r.reset.is_some_and(|(name, _)| name == pin.name) {
                write!(deck, " {reset}").unwrap();
            } else if pin.direction == Direction::Output {
                let node = format!("{prefix}out{j}");
                write!(deck, " {node}").unwrap();
                outputs.push(node);
            } else {
                deck.push_str(" 0");
            }
        }
        writeln!(deck, " {supply} 0 {}", cell.name).unwrap();
        let window = format!("FROM={}p TO={until}p", until - self.rest_ps / 2.0);
        for (i, node) in outputs.iter().enumerate() {
            writeln!(deck, ".meas tran min{i} MIN v({node}) {window}").unwrap();
            writeln!(deck, ".meas tran max{i} MAX v({node}) {window}").unwrap();
        }
        writeln!(
            deck,
            ".meas tran resting AVG i(V{prefix}dd) {window}\n.tran {step}p {until}p 0 {step}p"
        )
        .unwrap();
        Ok(deck)
    }

    fn capture_body(
        &self,
        cell: &Cell,
        corner: Corner,
        c: &Capture,
        prefix: &str,
    ) -> Result<String, Error> {
        let volts = corner.voltage;
        let [init, returned, measured] = c.clock_at_ps;
        let end = c.horizon_ps + self.settle_ps;
        // Every ramp that the capture makes bounds the step.
        let release = c.reset.and_then(|reset| reset.release());
        let step = self
            .step_ps
            .min(c.clock_ramp_ps / 100.0)
            .min(c.clock_return_ramp_ps / 100.0)
            .min(if c.data_at_ps.is_some() {
                c.data_ramp_ps / 100.0
            } else {
                f64::INFINITY
            })
            .min(release.map_or(f64::INFINITY, |(_, ramp_ps)| ramp_ps / 100.0));
        let (inactive, active) = if c.clock_edge == Rise {
            (0.0, volts)
        } else {
            (volts, 0.0)
        };
        let lead = |edge: Transition| lead(edge, c.rise_v, c.fall_v, volts);
        let supply = format!("{prefix}supply");
        let clock = format!("{prefix}ck");
        let data = format!("{prefix}d");
        let output = format!("{prefix}q");
        let mut deck = format!(
            "chronos sequential characterization\n{}\n.temp {}\n.options reltol=1e-5\nV{prefix}dd {supply} 0 {volts}\n",
            self.source, corner.temperature
        );
        let mut edges = vec![(0.0, inactive)];
        for (at, edge, from, to, width) in [
            (init, c.clock_edge, inactive, active, c.clock_ramp_ps),
            (
                returned,
                other(c.clock_edge),
                active,
                inactive,
                c.clock_return_ramp_ps,
            ),
            (measured, c.clock_edge, inactive, active, c.clock_ramp_ps),
        ] {
            ramp(&mut edges, at, lead(edge), from, to, width);
        }
        let first = if c.data_high { Transition::Fall } else { Rise };
        let (from, to) = if c.data_high {
            (volts, 0.0)
        } else {
            (0.0, volts)
        };
        // The data holds its level when a capture does not transition it,
        // and keeps its second level when it does not return.
        let mut transitions = vec![(0.0, from)];
        if let Some((first_at, second_at)) = c.data_at_ps {
            ramp(
                &mut transitions,
                first_at,
                lead(first),
                from,
                to,
                c.data_ramp_ps,
            );
            if let Some(second_at) = second_at {
                ramp(
                    &mut transitions,
                    second_at,
                    lead(other(first)),
                    to,
                    from,
                    c.data_ramp_ps,
                );
            }
        }
        writeln!(deck, "V{clock} {clock} 0 PWL({})", pwl(c.clock, &edges)?).unwrap();
        writeln!(deck, "V{data} {data} 0 PWL({})", pwl(c.data, &transitions)?).unwrap();
        // A clear or preset pin asserts its reset at one rail and releases to
        // the other over one ramp.
        let reset = format!("{prefix}rst");
        if let Some(pin) = c.reset {
            let (_, active_high) = pin.pin();
            let asserted = if active_high { volts } else { 0.0 };
            let inactive = volts - asserted;
            let waveform = match pin {
                Reset::Released {
                    release_at_ps,
                    ramp_ps,
                    ..
                } => {
                    let mut points = vec![(0.0, asserted)];
                    ramp(
                        &mut points,
                        release_at_ps,
                        lead(if active_high { Fall } else { Rise }),
                        asserted,
                        inactive,
                        ramp_ps,
                    );
                    format!("PWL({})", pwl(&reset, &points)?)
                }
                Reset::Asserted { .. } => format!("{asserted}"),
                Reset::Inactive { .. } => format!("{inactive}"),
            };
            writeln!(deck, "V{reset} {reset} 0 {waveform}").unwrap();
        }
        for (j, pin) in cell.pins.iter().enumerate() {
            if c.load_ff > 0.0
                && pin.direction == Direction::Output
                && (pin.name == c.output || c.load_all_outputs)
            {
                let node = if pin.name == c.output {
                    output.clone()
                } else {
                    format!("{prefix}unused{j}")
                };
                writeln!(deck, "C{prefix}load{j} {node} 0 {}f", c.load_ff).unwrap();
            }
        }
        write!(deck, "X{prefix}cell").unwrap();
        for (j, pin) in cell.pins.iter().enumerate() {
            if pin.name == c.clock {
                write!(deck, " {clock}").unwrap();
            } else if pin.name == c.data {
                write!(deck, " {data}").unwrap();
            } else if pin.name == c.output {
                write!(deck, " {output}").unwrap();
            } else if c.reset.is_some_and(|r| r.pin().0 == pin.name) {
                write!(deck, " {reset}").unwrap();
            } else if pin.direction == Direction::Output {
                write!(deck, " {prefix}unused{j}").unwrap();
            } else {
                deck.push_str(" 0");
            }
        }
        writeln!(deck, " {supply} 0 {}", cell.name).unwrap();
        // Each target is the first output crossing after the clock returned,
        // long after the initializing capture settled.
        let clock_v = if c.clock_edge == Rise {
            c.rise_v
        } else {
            c.fall_v
        };
        for (key, volts_at) in [
            ("delay", c.output_v),
            ("lo", c.slew_from_v),
            ("hi", c.slew_to_v),
        ] {
            writeln!(
                deck,
                ".meas tran {key} TRIG v({clock}) VAL={clock_v} {}=2 TARG v({output}) VAL={volts_at} {}=1 TD={returned}p",
                c.clock_edge, c.output_edge
            )
            .unwrap();
        }
        // Each charge covers one transition of its source: from the start
        // of its ramp to halfway to the crossing that follows it, or to the
        // end of the run when none does, and never less than one step.
        let window = |at: f64, ramp_ps: f64, following: &[f64]| {
            let from = at - ramp_ps;
            let to = following
                .iter()
                .copied()
                .filter(|&next| next > at)
                .map(|next| (at + next) / 2.0)
                .min_by(f64::total_cmp)
                .map_or(end, |to| to.min(end));
            (from, to.max(from + step))
        };
        let data_window = c.data_at_ps.map(|(first_at, second_at)| {
            window(
                first_at,
                c.data_ramp_ps,
                &[second_at.unwrap_or(f64::INFINITY), measured],
            )
        });
        let release = release.map(|(at, ramp_ps)| window(at, ramp_ps, &[measured]));
        // The clock's window ends halfway to the data's return, if any.
        let returning: Vec<f64> = c.data_at_ps.and_then(|(_, at)| at).into_iter().collect();
        let (clock_from, clock_to) = window(measured, c.clock_ramp_ps, &returning);
        for (key, source, bounds) in [
            ("q_ck", &clock, Some((clock_from, clock_to))),
            ("q_d", &data, data_window),
            ("q_r", &reset, release),
        ] {
            if let Some((from, to)) = bounds {
                writeln!(
                    deck,
                    ".meas tran {key} INTEG i(V{source}) FROM={from}p TO={to}p"
                )
                .unwrap();
            }
        }
        // The supply charge around the two clock edges whose energy a table
        // holds, over the windows `supply_windows` states.
        let supply = supply_windows(c, volts, end);
        for (key, window) in [("e_ret", supply.returned), ("e_ck", Some(supply.measured))] {
            if let Some((from, to)) = window {
                writeln!(
                    deck,
                    ".meas tran {key} INTEG i(V{prefix}dd) FROM={from}p TO={to}p"
                )
                .unwrap();
            }
        }
        // The last solver point can fall just short of the stop time.
        writeln!(deck, ".meas tran final FIND v({output}) AT={}p", end - step).unwrap();
        writeln!(deck, ".tran {step}p {end}p 0 {step}p").unwrap();
        Ok(deck)
    }

    fn check(&self) -> Result<(), Error> {
        if !self.step_ps.is_finite()
            || self.step_ps <= 0.0
            || !self.settle_ps.is_finite()
            || self.settle_ps <= 0.0
            || !self.rest_ps.is_finite()
            || self.rest_ps <= 0.0
        {
            return Err(Error::Invalid(
                "ngspice transient step or settling time".into(),
            ));
        }
        Ok(())
    }

    // Ask ngspice to read the same cell and includes as the transient decks.
    // Its deck listing joins continuation lines and includes nested model files.
    // Looking for an unused prefix also keeps generated instance and device
    // names clear of the model, without a second implementation of SPICE syntax.
    fn testbench_prefix(&self, mut probe: String) -> Result<String, Error> {
        probe.push_str(".control\nlisting deck\nquit\n.endc\n.end\n");
        let output = run(&probe).map_err(|e| Error::Simulation(format!("ngspice: {e}")))?;
        let log = simulator_log(&output)?;
        unused_prefix(&log)
    }
}

/// The fraction of a ramp before its crossing: the input threshold on a
/// rise, its complement on a fall.
fn lead(edge: Transition, rise_v: f64, fall_v: f64, volts: f64) -> f64 {
    if edge == Rise {
        rise_v / volts
    } else {
        1.0 - fall_v / volts
    }
}

/// The supply windows of a capture, in ps, around the inactive edge that
/// returns the clock and around the measured edge, with the rests that end
/// them. A window runs from the start of its edge's ramp to the start of the
/// ramp that follows it, or to `end` for the measured edge; its rest runs
/// from the end of the ramp to the end of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SupplyWindows {
    /// `None` when another ramp has started before the return ramp does.
    returned: Option<(f64, f64)>,
    returned_rest: f64,
    measured: (f64, f64),
    measured_rest: f64,
}

fn supply_windows(c: &Capture<'_>, volts: f64, end: f64) -> SupplyWindows {
    let [_, returned, measured] = c.clock_at_ps;
    let lead = |edge: Transition| lead(edge, c.rise_v, c.fall_v, volts);
    let returned_from = returned - lead(other(c.clock_edge)) * c.clock_return_ramp_ps;
    let measured_from = measured - lead(c.clock_edge) * c.clock_ramp_ps;
    let next = c
        .data_at_ps
        .map(|(first_at, _)| {
            first_at - lead(if c.data_high { Fall } else { Rise }) * c.data_ramp_ps
        })
        .into_iter()
        .chain(c.reset.and_then(|r| {
            let (at, ramp_ps) = r.release()?;
            let (_, active_high) = r.pin();
            Some(at - lead(if active_high { Fall } else { Rise }) * ramp_ps)
        }))
        .chain([measured_from])
        .filter(|&at| at > returned_from)
        .map(|at| at.min(end))
        .min_by(f64::total_cmp);
    let returned_end = returned + (1.0 - lead(other(c.clock_edge))) * c.clock_return_ramp_ps;
    SupplyWindows {
        returned: next.map(|next| (returned_from, next)),
        returned_rest: next.map_or(0.0, |next| next - returned_end),
        measured: (measured_from, end),
        measured_rest: end - (measured + (1.0 - lead(c.clock_edge)) * c.clock_ramp_ps),
    }
}

/// Add a ramp to the breakpoints of a source: a crossing at `at`, where the
/// ramp has completed the fraction `lead`, from `from` to `to` over `ramp_ps`.
fn ramp(points: &mut Vec<(f64, f64)>, at: f64, lead: f64, from: f64, to: f64, ramp_ps: f64) {
    points.push((at - lead * ramp_ps, from));
    points.push((at + (1.0 - lead) * ramp_ps, to));
}

fn pwl(pin: &str, points: &[(f64, f64)]) -> Result<String, Error> {
    // At a large absolute time even a positive ramp duration can round
    // away. ngspice accepts repeated or reversed times with a warning.
    if !points
        .windows(2)
        .all(|p| p[0].0 < p[1].0 && p[1].0.is_finite())
    {
        return Err(Error::Invalid(format!(
            "PWL breakpoints for {pin} must have finite, increasing times"
        )));
    }
    Ok(points
        .iter()
        .map(|(at, volts)| format!("{at}p {volts}"))
        .collect::<Vec<_>>()
        .join(" "))
}

fn unused_prefix(listing: &str) -> Result<String, Error> {
    if !listing.lines().any(|line| line == ".end") {
        return Err(Error::Simulation(
            "ngspice did not return a complete model listing".into(),
        ));
    }
    let listing = listing.to_ascii_lowercase();
    let mut prefix = String::from("chronos_");
    while listing.contains(&prefix) {
        prefix.push('_');
    }
    Ok(prefix)
}

impl Simulator for Ngspice<'_> {
    fn validate_cells(&self, cells: &[Cell]) -> Result<(), Error> {
        let mut names = BTreeSet::new();
        for cell in cells {
            if !names.insert(cell.name.to_ascii_lowercase()) {
                return Err(Error::AmbiguousSubcircuit(cell.name.clone()));
            }
        }
        Ok(())
    }

    fn simulate(
        &self,
        cell: &Cell,
        corner: Corner,
        points: &[Stimulus],
    ) -> Result<Vec<Measurement>, Error> {
        identifier(&cell.name)?;
        self.check()?;
        let Some(first) = points.first() else {
            return Ok(Vec::new());
        };
        let prefix = self.testbench_prefix(self.deck_body(cell, corner, first, "probe_"))?;
        points
            .iter()
            .map(|p| {
                let mut deck = self.deck_body(cell, corner, p, &prefix);
                deck.push_str(".end\n");
                let output = run(&deck).map_err(|e| Error::Simulation(format!("ngspice: {e}")))?;
                let log = simulator_log(&output)?;
                let read = |key| {
                    measurement(&log, key).ok_or_else(|| {
                        Error::Measurement(format!("{} {p:?}: missing or invalid {key}", cell.name))
                    })
                };
                Ok(Measurement {
                    delay_ps: read("delay")? * 1e12,
                    slew_ps: read("slew")? * 1e12,
                    charge_fc: read("charge")? * 1e15,
                    supply_fc: -read("supply")? * 1e15,
                    rest_ps: [LEAD_IN_PS, self.settle_ps],
                })
            })
            .collect()
    }

    fn leakage(&self, cell: &Cell, corner: Corner, states: &[&[&str]]) -> Result<Vec<f64>, Error> {
        identifier(&cell.name)?;
        self.check()?;
        let Some(first) = states.first() else {
            return Ok(Vec::new());
        };
        let prefix = self.testbench_prefix(self.leakage_body(cell, corner, first, "probe_"))?;
        states
            .iter()
            .map(|high| {
                let mut deck = self.leakage_body(cell, corner, high, &prefix);
                deck.push_str(".end\n");
                let output = run(&deck).map_err(|e| Error::Simulation(format!("ngspice: {e}")))?;
                let log = simulator_log(&output)?;
                measurement(&log, "leakage").map_or_else(
                    || {
                        Err(Error::Measurement(format!(
                            "{} {high:?}: missing or invalid leakage",
                            cell.name
                        )))
                    },
                    // The supply current is negative while the source delivers.
                    |amperes| Ok(-amperes),
                )
            })
            .collect()
    }

    fn capture(
        &self,
        cell: &Cell,
        corner: Corner,
        captures: &[Capture],
    ) -> Result<Vec<Outcome>, Error> {
        identifier(&cell.name)?;
        self.check()?;
        let Some(first) = captures.first() else {
            return Ok(Vec::new());
        };
        let prefix = self.testbench_prefix(self.capture_body(cell, corner, first, "probe_")?)?;
        captures
            .iter()
            .map(|c| {
                let mut deck = self.capture_body(cell, corner, c, &prefix)?;
                deck.push_str(".end\n");
                let output = run(&deck).map_err(|e| Error::Simulation(format!("ngspice: {e}")))?;
                let log = simulator_log(&output)?;
                let interval = |key| measurement(&log, key).map(|seconds| seconds * 1e12);
                let read = |key| {
                    measurement(&log, key).ok_or_else(|| {
                        Error::Measurement(format!("{} {c:?}: missing or invalid {key}", cell.name))
                    })
                };
                let charge = |key: &str, present: bool| {
                    if !present {
                        // A source that does not switch has no charge.
                        return Ok(0.0);
                    }
                    measurement(&log, key).map_or_else(
                        || {
                            Err(Error::Measurement(format!(
                                "{} {c:?}: missing or invalid {key}",
                                cell.name
                            )))
                        },
                        |coulombs| Ok(coulombs * 1e15),
                    )
                };
                let (lo, hi) = (interval("lo"), interval("hi"));
                let supply = supply_windows(c, corner.voltage, c.horizon_ps + self.settle_ps);
                let (return_fc, return_rest) = match supply.returned {
                    Some(_) => (read("e_ret")?, supply.returned_rest),
                    None => (0.0, 0.0),
                };
                Ok(Outcome {
                    delay_ps: interval("delay"),
                    slew_ps: lo.zip(hi).map(|(lo, hi)| (hi - lo).abs()),
                    final_v: read("final")?,
                    clock_charge_fc: read("q_ck")? * 1e15,
                    data_charge_fc: charge("q_d", c.data_at_ps.is_some())?,
                    reset_charge_fc: charge("q_r", c.reset.is_some_and(|r| r.release().is_some()))?,
                    // The supply current is negative while the source delivers.
                    supply_fc: [-return_fc * 1e15, -read("e_ck")? * 1e15],
                    rest_ps: [return_rest, supply.measured_rest],
                })
            })
            .collect()
    }

    fn resting(&self, cell: &Cell, corner: Corner, states: &[Rest<'_>]) -> Result<Vec<f64>, Error> {
        identifier(&cell.name)?;
        self.check()?;
        let Some(first) = states.first() else {
            return Ok(Vec::new());
        };
        let ff = cell.ff.as_ref().ok_or_else(|| {
            Error::Invalid(format!(
                "{}: expected a flip-flop for resting leakage",
                cell.name
            ))
        })?;
        let pins = cell
            .pins
            .iter()
            .filter(|pin| pin.direction == Direction::Output);
        let outputs = state_outputs(cell, "ff", &ff.variable1, &ff.variable2, pins)?;
        if outputs.is_empty() {
            return Err(Error::Invalid(format!(
                "{}: no output shows the stored bit",
                cell.name
            )));
        }
        let prefix = self.testbench_prefix(self.resting_body(cell, corner, first, "probe_")?)?;
        // A delayed internal clock can still be open when D changes. On a
        // failed measurement, allow one extra rest interval between ramps
        // and before sampling, then require the same rail checks again.
        let longer = Self {
            settle_ps: self.settle_ps + self.rest_ps,
            ..*self
        };
        states
            .iter()
            .map(|r| {
                let measure = |backend: &Self| {
                    let mut deck = backend.resting_body(cell, corner, r, &prefix)?;
                    deck.push_str(".end\n");
                    let output =
                        run(&deck).map_err(|e| Error::Simulation(format!("ngspice: {e}")))?;
                    let log = simulator_log(&output)?;
                    resting_current(&log, &cell.name, &outputs, r, corner.voltage)
                };
                match measure(self) {
                    Err(Error::Measurement(_)) => measure(&longer),
                    result => result,
                }
            })
            .collect()
    }
}

// Check the state over the same window as the supply measurement. An output
// that reaches its rail only at the end cannot validate the whole average.
fn resting_current(
    log: &str,
    cell: &str,
    outputs: &[(&str, bool)],
    state: &Rest<'_>,
    voltage: f64,
) -> Result<f64, Error> {
    let read = |key: &str| {
        measurement(log, key).ok_or_else(|| {
            Error::Measurement(format!("{cell} {state:?}: missing or invalid {key}"))
        })
    };
    for (i, &(pin, inverting)) in outputs.iter().enumerate() {
        let high = state.state_high != inverting;
        let min = read(&format!("min{i}"))?;
        let max = read(&format!("max{i}"))?;
        if !at_rail(min, high, voltage) || !at_rail(max, high, voltage) {
            let rail = if high { voltage } else { 0.0 };
            return Err(Error::Measurement(format!(
                "{cell}/{pin} {state:?}: measured {min}..{max} V during leakage, expected the {rail} V rail"
            )));
        }
    }
    // The supply current is negative while the source delivers.
    Ok(-read("resting")?)
}

fn run(deck: &str) -> std::io::Result<Output> {
    let mut child = Command::new("ngspice")
        .args(["-n", "-b"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    // Drain both pipes even while a large model file is being written.
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(deck.as_bytes()));
        let output = child.wait_with_output()?;
        // On early exit the simulator diagnostic explains a broken stdin pipe.
        if output.status.success() {
            writer.join().unwrap()?;
        }
        Ok(output)
    })
}

fn simulator_log(output: &Output) -> Result<Cow<'_, str>, Error> {
    let log = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    // An ignored definition can also be a dependency of the cell being measured.
    if let Some(name) = stderr.lines().chain(log.lines()).find_map(|line| {
        line.trim()
            .strip_prefix("Warning: redefinition of .subckt ")?
            .strip_suffix(", ignored")
    }) {
        return Err(Error::AmbiguousSubcircuit(name.to_owned()));
    }
    if !output.status.success() {
        return Err(Error::Simulation(format!(
            "ngspice: {}: {stderr}",
            output.status
        )));
    }
    Ok(log)
}

// ngspice can exit successfully even when a crossing is missing.
fn measurement(log: &str, name: &str) -> Option<f64> {
    let mut readings = log.lines().filter_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == name).then_some(value)
    });
    let value = readings
        .next()?
        .split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()?;
    (value.is_finite() && readings.next().is_none()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resting_current_requires_both_rails_over_the_entire_window() {
        let state = Rest {
            clock: "CK",
            clock_edge: Rise,
            clock_high: true,
            data: "D",
            data_high: false,
            state_high: true,
            clock_ramp_ps: 10.0,
            data_ramp_ps: 10.0,
            reset: None,
        };
        let read =
            |log: &str| resting_current(log, "DFF", &[("Q", false), ("QN", true)], &state, 1.2);
        let log = "min0 = 1.19\nmax0 = 1.21\nmin1 = -0.01\nmax1 = 0.01\nresting = -2e-9\n";
        assert_eq!(read(log).unwrap(), 2e-9);
        for (from, to) in [
            ("min0 = 1.19", "min0 = 0.6"),
            ("max1 = 0.01", "max1 = 0.6"),
            ("min1 = -0.01", ""),
        ] {
            assert!(matches!(
                read(&log.replace(from, to)),
                Err(Error::Measurement(_))
            ));
        }
    }

    #[test]
    fn a_ramp_must_have_distinct_breakpoints_at_its_scheduled_time() {
        let mut points = vec![(0.0, 0.0)];
        ramp(&mut points, 500.0, 0.5, 0.0, 1.0, 1e-16);
        assert!(matches!(pwl("D", &points), Err(Error::Invalid(s)) if s.contains("D")));
    }

    #[test]
    fn testbench_names_require_a_complete_listing_and_an_unused_prefix() {
        let definitions = ".global ChRoNoS_In\n+ CHRONOS__unused2\n";
        assert!(matches!(
            unused_prefix(definitions),
            Err(Error::Simulation(_))
        ));
        let prefix = unused_prefix(&format!("{definitions}.end\n")).unwrap();
        assert!(!definitions
            .to_ascii_lowercase()
            .contains(&prefix.to_ascii_lowercase()));
    }

    #[test]
    fn ignored_definition_invalidates_successful_measurements() {
        let output = Output {
            status: Default::default(),
            stdout: b"d0 = 3e-12\ns0 = 4e-12\nq0 = -3e-15\n".to_vec(),
            stderr: b"Warning: redefinition of .subckt buf, ignored\n".to_vec(),
        };
        assert!(
            matches!(simulator_log(&output), Err(Error::AmbiguousSubcircuit(name)) if name == "buf")
        );
    }
}
