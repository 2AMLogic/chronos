//! Each stimulus has its own deck with one instance of the subcircuit, so
//! that nodes a model shares between instances, such as `.global` ones,
//! cannot couple two measurements. Decks go to ngspice on stdin.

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
/// followed by supply and ground. Each transient runs separately after a
/// listing-only invocation for the group of stimuli.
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

    fn deck_body(&self, cell: &Cell, corner: Corner, p: &Stimulus, prefix: &str) -> String {
        // Start at the DC operating point, with a short flat lead-in.
        let start = 10.0;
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
        writeln!(deck, ".tran {step}p {until}p 0 {step}p").unwrap();
        deck
    }

    // Ask ngspice to read the same cell and includes as the transient decks.
    // Its deck listing joins continuation lines and includes nested model files.
    // Looking for an unused prefix also keeps generated instance and device
    // names clear of the model, without a second implementation of SPICE syntax.
    fn testbench_prefix(
        &self,
        cell: &Cell,
        corner: Corner,
        point: &Stimulus,
    ) -> Result<String, Error> {
        let mut probe = self.deck_body(cell, corner, point, "probe_");
        probe.push_str(".control\nlisting deck\nquit\n.endc\n.end\n");
        let output = run(&probe).map_err(|e| Error::Simulation(format!("ngspice: {e}")))?;
        let log = simulator_log(&output)?;
        unused_prefix(&log)
    }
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
        if !self.step_ps.is_finite()
            || self.step_ps <= 0.0
            || !self.settle_ps.is_finite()
            || self.settle_ps <= 0.0
        {
            return Err(Error::Invalid(
                "ngspice transient step or settling time".into(),
            ));
        }
        let Some(first) = points.first() else {
            return Ok(Vec::new());
        };
        let prefix = self.testbench_prefix(cell, corner, first)?;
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
                })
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

#[cfg(test)]
mod tests {
    use super::*;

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
