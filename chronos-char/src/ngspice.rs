//! Independent copies of one subcircuit share a transient analysis and
//! ideal supply. The circuit and all measurements go to ngspice on stdin.

use super::{identifier, Corner, Error, Measurement, Simulator, Stimulus};
use chronos::liberty::{Cell, Direction};
use chronos::sta::Transition::Rise;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::io::Write as _;
use std::process::{Command, Output, Stdio};

/// The ngspice backend. Use only trusted SPICE input, including any files
/// referenced by `.include`. Subcircuit terminals are in Liberty pin order
/// followed by supply and ground. Runs one process at a time per sweep.
pub struct Ngspice<'a> {
    /// Model and subcircuit definitions, without a title, analyses or `.end`.
    pub source: &'a str,
    /// Maximum transient step in ps.
    pub step_ps: f64,
    /// Time to wait after the ramp for the output to settle, in ps.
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

    fn deck(&self, cell: &Cell, corner: Corner, points: &[Stimulus]) -> String {
        // Start at the DC operating point, with a short flat lead-in.
        let start = 10.0;
        let mut stop: f64 = 0.0;
        let mut step = self.step_ps;
        let mut deck = format!(
            "chronos combinational characterization\n{}\n.temp {}\n.options reltol=1e-5\nVdd supply 0 {}\n",
            self.source, corner.temperature, corner.voltage
        );
        for (i, p) in points.iter().enumerate() {
            let end = start + p.ramp_ps;
            let until = end + self.settle_ps;
            stop = stop.max(until);
            step = step.min(p.ramp_ps / 100.0);
            let (before, after) = if p.input_edge == Rise {
                (0.0, corner.voltage)
            } else {
                (corner.voltage, 0.0)
            };
            writeln!(
                deck,
                "Vin{i} in{i} 0 PWL(0 {before} {start}p {before} {end}p {after})"
            )
            .unwrap();
            if p.load_ff > 0.0 {
                writeln!(deck, "Cload{i} out{i} 0 {}f", p.load_ff).unwrap();
            }
            write!(deck, "X{i}").unwrap();
            for (j, pin) in cell.pins.iter().enumerate() {
                if pin.name == p.input {
                    write!(deck, " in{i}").unwrap();
                } else if pin.name == p.output {
                    write!(deck, " out{i}").unwrap();
                } else if pin.direction == Direction::Output {
                    write!(deck, " unused{i}_{j}").unwrap();
                } else if p.high.contains(&pin.name.as_str()) {
                    deck.push_str(" supply");
                } else {
                    deck.push_str(" 0");
                }
            }
            writeln!(deck, " supply 0 {}", cell.name).unwrap();
            let edge = p.output_edge;
            writeln!(
                deck,
                ".meas tran d{i} TRIG v(in{i}) VAL={} {}=1 TARG v(out{i}) VAL={} {edge}=1",
                p.input_v, p.input_edge, p.output_v
            )
            .unwrap();
            writeln!(
                deck,
                ".meas tran s{i} TRIG v(out{i}) VAL={} {edge}=1 TARG v(out{i}) VAL={} {edge}=1",
                p.slew_from_v, p.slew_to_v
            )
            .unwrap();
            writeln!(deck, ".meas tran q{i} INTEG i(Vin{i}) FROM=0 TO={until}p").unwrap();
        }
        writeln!(deck, ".tran {step}p {stop}p 0 {step}p\n.end").unwrap();
        deck
    }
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
        if !self.step_ps.is_finite()
            || self.step_ps <= 0.0
            || !self.settle_ps.is_finite()
            || self.settle_ps <= 0.0
        {
            return Err(Error::Invalid(
                "ngspice transient step or settling time".into(),
            ));
        }
        let mut results = Vec::with_capacity(points.len());
        for batch in points.chunks(16) {
            let deck = self.deck(cell, corner, batch);
            let output = run(&deck).map_err(|e| Error::Simulation(format!("ngspice: {e}")))?;
            let log = measurement_log(&output)?;
            for (i, p) in batch.iter().enumerate() {
                let read = |kind| {
                    let key = format!("{kind}{i}");
                    measurement(&log, &key).ok_or_else(|| {
                        Error::Measurement(format!("{} {p:?}: missing or invalid {key}", cell.name))
                    })
                };
                results.push(Measurement {
                    delay_ps: read('d')? * 1e12,
                    slew_ps: read('s')? * 1e12,
                    charge_fc: read('q')? * 1e15,
                });
            }
        }
        Ok(results)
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

fn measurement_log(output: &Output) -> Result<Cow<'_, str>, Error> {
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
    fn ignored_definition_invalidates_successful_measurements() {
        let output = Output {
            status: Default::default(),
            stdout: b"d0 = 3e-12\ns0 = 4e-12\nq0 = -3e-15\n".to_vec(),
            stderr: b"Warning: redefinition of .subckt buf, ignored\n".to_vec(),
        };
        assert!(
            matches!(measurement_log(&output), Err(Error::AmbiguousSubcircuit(name)) if name == "buf")
        );
    }
}
