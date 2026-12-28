//! Each stimulus and each capture has its own deck with one instance of the
//! subcircuit, so that nodes a model shares between instances, such as
//! `.global` ones, cannot couple two measurements. Decks go to ngspice on
//! stdin.

use super::{
    flop, identifier, other, ramp_lead, Assertion, Capture, Corner, Error, Measurement, Outcome,
    Reset, Simulator, Stimulus,
};
use chronos::liberty::{Cell, Direction};
use chronos::sta::Transition::{self, Fall, Rise};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt::{Debug, Write};
use std::io::Write as _;
use std::process::{Command, Output, Stdio};

/// The lead-in before an input ramp, in ps, and the transient an operating
/// point is read over, in ps: ngspice takes no `.meas` on an `.op`
/// analysis, so a transient that starts at the operating point and changes
/// nothing stands in for it, in steps of a tenth of it.
const LEAD_IN_PS: f64 = 10.0;
const OPERATING_POINT_PS: f64 = 1.0;

// Measurement names for crossing each assertion threshold in the output
// direction and in the opposite direction.
const ASSERTION_CROSSINGS: [(&str, &str); 3] = [
    ("delay", "delay_back"),
    ("lo", "lo_back"),
    ("hi", "hi_back"),
];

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
}

impl<'a> Ngspice<'a> {
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            step_ps: 0.1,
            settle_ps: 500.0,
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
        let lead = |edge| ramp_lead(edge, c.rise_v, c.fall_v, volts);
        let supply = format!("{prefix}supply");
        let clock = format!("{prefix}ck");
        let data = format!("{prefix}d");
        let output = format!("{prefix}q");
        let mut deck = format!(
            "chronos sequential characterization\n{}\n.temp {}\n.options reltol=1e-5\nV{prefix}dd {supply} 0 {volts}\n",
            self.source, corner.temperature
        );
        let mut edges = vec![(0.0, inactive)];
        for (at, edge, from, to) in [
            (init, c.clock_edge, inactive, active),
            (returned, other(c.clock_edge), active, inactive),
            (measured, c.clock_edge, inactive, active),
        ] {
            ramp(&mut edges, at, lead(edge), from, to, c.clock_ramp_ps);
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
        if c.load_ff > 0.0 {
            writeln!(deck, "C{prefix}load {output} 0 {}f", c.load_ff).unwrap();
        }
        instance(
            &mut deck,
            cell,
            prefix,
            c.clock,
            c.data,
            c.output,
            c.reset.as_ref().map(|reset| reset.pin().0),
        );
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
        // The last solver point can fall just short of the stop time.
        writeln!(deck, ".meas tran final FIND v({output}) AT={}p", end - step).unwrap();
        writeln!(deck, ".tran {step}p {end}p 0 {step}p").unwrap();
        Ok(deck)
    }

    // One assertion of the asynchronous pin, the clock at rest after the
    // initializing capture. The delay runs from the crossing of the
    // assertion to the output's.
    fn assertion_body(
        &self,
        cell: &Cell,
        corner: Corner,
        a: &Assertion,
        prefix: &str,
    ) -> Result<String, Error> {
        let volts = corner.voltage;
        let [init, returned] = a.clock_at_ps;
        let end = a.horizon_ps + self.settle_ps;
        // Every ramp that the deck makes bounds the step.
        let step = self
            .step_ps
            .min(a.clock_ramp_ps / 100.0)
            .min(a.ramp_ps / 100.0);
        let (inactive, active) = if a.clock_edge == Rise {
            (0.0, volts)
        } else {
            (volts, 0.0)
        };
        let lead = |edge| ramp_lead(edge, a.rise_v, a.fall_v, volts);
        let supply = format!("{prefix}supply");
        let clock = format!("{prefix}ck");
        let data = format!("{prefix}d");
        let output = format!("{prefix}q");
        let reset = format!("{prefix}rst");
        let mut deck = format!(
            "chronos sequential characterization\n{}\n.temp {}\n.options reltol=1e-5\nV{prefix}dd {supply} 0 {volts}\n",
            self.source, corner.temperature
        );
        let mut edges = vec![(0.0, inactive)];
        for (at, edge, from, to) in [
            (init, a.clock_edge, inactive, active),
            (returned, other(a.clock_edge), active, inactive),
        ] {
            ramp(&mut edges, at, lead(edge), from, to, a.clock_ramp_ps);
        }
        writeln!(deck, "V{clock} {clock} 0 PWL({})", pwl(&clock, &edges)?).unwrap();
        let level = if a.data_high { volts } else { 0.0 };
        writeln!(deck, "V{data} {data} 0 {level}").unwrap();
        // The pin asserts its reset at one rail, from the other over one ramp.
        let assertion = if a.active_high { Rise } else { Fall };
        let asserted = if a.active_high { volts } else { 0.0 };
        let inactive = volts - asserted;
        let mut points = vec![(0.0, inactive)];
        ramp(
            &mut points,
            a.assert_at_ps,
            lead(assertion),
            inactive,
            asserted,
            a.ramp_ps,
        );
        writeln!(deck, "V{reset} {reset} 0 PWL({})", pwl(&reset, &points)?).unwrap();
        let assert_start = points[1].0;
        if a.load_ff > 0.0 {
            writeln!(deck, "C{prefix}load {output} 0 {}f", a.load_ff).unwrap();
        }
        instance(
            &mut deck,
            cell,
            prefix,
            a.clock,
            a.data,
            a.output,
            Some(a.pin),
        );
        // Search from the start of the assertion ramp. Each time is
        // relative to the input crossing, so it can be negative. Use the
        // last crossings in both directions to distinguish the transition
        // into the reset state from earlier excursions.
        let reset_v = if assertion == Rise {
            a.rise_v
        } else {
            a.fall_v
        };
        let thresholds = [a.output_v, a.slew_from_v, a.slew_to_v];
        for ((forward, backward), volts_at) in ASSERTION_CROSSINGS.into_iter().zip(thresholds) {
            for (key, edge) in [(forward, a.output_edge), (backward, other(a.output_edge))] {
                writeln!(
                    deck,
                    ".meas tran {key} TRIG v({reset}) VAL={reset_v} {assertion}=1 TARG v({output}) VAL={volts_at} {edge}=LAST TD={assert_start}p"
                ).unwrap();
            }
        }
        writeln!(
            deck,
            ".meas tran q_r INTEG i(V{reset}) FROM={assert_start}p TO={end}p"
        )
        .unwrap();
        writeln!(
            deck,
            ".meas tran initial FIND v({output}) AT={assert_start}p"
        )
        .unwrap();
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

/// Append the instance of a sequential cell to `deck`: the Liberty pins
/// `clock`, `data`, `output` and the asynchronous `reset` on the testbench
/// nodes of `prefix`, every other output on a spare node and every other
/// input grounded, then supply and ground.
fn instance(
    deck: &mut String,
    cell: &Cell,
    prefix: &str,
    clock: &str,
    data: &str,
    output: &str,
    reset: Option<&str>,
) {
    write!(deck, "X{prefix}cell").unwrap();
    for (j, pin) in cell.pins.iter().enumerate() {
        if pin.name == clock {
            write!(deck, " {prefix}ck").unwrap();
        } else if pin.name == data {
            write!(deck, " {prefix}d").unwrap();
        } else if pin.name == output {
            write!(deck, " {prefix}q").unwrap();
        } else if reset == Some(pin.name.as_str()) {
            write!(deck, " {prefix}rst").unwrap();
        } else if pin.direction == Direction::Output {
            write!(deck, " {prefix}unused{j}").unwrap();
        } else {
            deck.push_str(" 0");
        }
    }
    writeln!(deck, " {prefix}supply 0 {}", cell.name).unwrap();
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
                outcome(
                    &log,
                    cell,
                    c,
                    [
                        true,
                        c.data_at_ps.is_some(),
                        c.reset.is_some_and(|r| r.release().is_some()),
                    ],
                )
            })
            .collect()
    }

    fn assert(
        &self,
        cell: &Cell,
        corner: Corner,
        assertions: &[Assertion],
    ) -> Result<Vec<Outcome>, Error> {
        identifier(&cell.name)?;
        self.check()?;
        let Some(first) = assertions.first() else {
            return Ok(Vec::new());
        };
        let prefix = self.testbench_prefix(self.assertion_body(cell, corner, first, "probe_")?)?;
        assertions
            .iter()
            .map(|a| {
                let mut deck = self.assertion_body(cell, corner, a, &prefix)?;
                deck.push_str(".end\n");
                let output = run(&deck).map_err(|e| Error::Simulation(format!("ngspice: {e}")))?;
                let log = simulator_log(&output)?;
                let initial_v = measurement(&log, "initial").ok_or_else(|| {
                    Error::Measurement(format!(
                        "{} {a:?}: missing or invalid initial voltage",
                        cell.name
                    ))
                })?;
                // The clock only captures beforehand and the data never
                // moves: the assertion alone has a charge.
                let mut reading = outcome(&log, cell, a, [false, false, true])?;
                if !flop::at_rail(initial_v, other(a.output_edge), corner.voltage)
                    || assertion_has_reversal(&log)
                {
                    reading.delay_ps = None;
                    reading.slew_ps = None;
                }
                Ok(reading)
            })
            .collect()
    }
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

// A reverse crossing after the first selected crossing invalidates the
// measurement. ngspice omits thresholds without a reverse crossing.
fn assertion_has_reversal(log: &str) -> bool {
    let first = ASSERTION_CROSSINGS
        .iter()
        .filter_map(|(forward, _)| measurement(log, forward))
        .reduce(f64::min);
    first.is_some_and(|first| {
        ASSERTION_CROSSINGS
            .iter()
            .any(|(_, backward)| measurement(log, backward).is_some_and(|reverse| reverse >= first))
    })
}

/// The outcome one sequential deck's log states, for `deck`: its delay and
/// slew intervals, its final level and, in femtocoulombs, the charges of
/// the clock, data and reset sources among those that `switched` names. A
/// source that did not switch has no charge.
fn outcome(
    log: &str,
    cell: &Cell,
    deck: impl Debug,
    switched: [bool; 3],
) -> Result<Outcome, Error> {
    let interval = |key| measurement(log, key).map(|seconds| seconds * 1e12);
    let read = |key: &str| {
        measurement(log, key).ok_or_else(|| {
            Error::Measurement(format!("{} {deck:?}: missing or invalid {key}", cell.name))
        })
    };
    let charge = |key: &str, switched: bool| -> Result<f64, Error> {
        // A source that does not switch has no charge.
        Ok(if switched { read(key)? * 1e15 } else { 0.0 })
    };
    let [clock, data, reset] = switched;
    let (lo, hi) = (interval("lo"), interval("hi"));
    Ok(Outcome {
        delay_ps: interval("delay"),
        slew_ps: lo.zip(hi).map(|(lo, hi)| (hi - lo).abs()),
        final_v: read("final")?,
        clock_charge_fc: charge("q_ck", clock)?,
        data_charge_fc: charge("q_d", data)?,
        reset_charge_fc: charge("q_r", reset)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_rebound_can_split_the_last_forward_crossings() {
        // The rebound recrosses the delay threshold alone, leaving the
        // first slew crossing on an earlier edge.
        let crossings = "lo = -4e-12\ndelay_back = 5e-12\ndelay = 20e-12\nhi = 30e-12\n";
        assert!(assertion_has_reversal(crossings));

        // If the output also recrossed the first slew threshold, all
        // three final forward crossings belong to the later transition.
        let crossings =
            "delay_back = 5e-12\nlo_back = 6e-12\nlo = 15e-12\ndelay = 20e-12\nhi = 30e-12\n";
        assert!(!assertion_has_reversal(crossings));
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
