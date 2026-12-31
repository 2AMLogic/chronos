//! Each stimulus and each capture has its own deck with one instance of the
//! subcircuit, so that nodes a model shares between instances, such as
//! `.global` ones, cannot couple two measurements. Decks go to ngspice on
//! stdin.

use super::flop::{at_rail, control_pins, named_pin, resets, state_outputs, ResetPin};
use super::{
    flop, identifier, other, ramp_lead, Assertion, Capture, Corner, Error, Held, Measurement,
    Outcome, PulseProbe, PulseTrial, Reset, Rest, Simulator, Stimulus, Toggle, Toggled,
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
/// listing-only invocation for the group of stimuli. Before listing a
/// sequential batch, the backend checks that every declared `clear` and
/// `preset` names its own input pin, and that each requested asynchronous
/// control is one of them, with the declared polarity for a capture or
/// assertion. Clock, data, observed output and controls must have distinct
/// terminals of the appropriate direction. When clear and preset are both
/// asserted, a resting request must specify the forced value of the first
/// state variable. A latch with an asynchronous pin asserted must request
/// that pin's reset state at either enable level, and one resting open with
/// no pin asserted must request its data as the stored bit.
/// Invalid requests return [`Error::Invalid`] before simulation.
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
    /// Time a sequential cell rests in the deck that reads the leakage of a
    /// state, in ps, beyond `settle_ps`, in place of `rest_ps`. The current
    /// is averaged over the latter half. A node left between off
    /// transistors settles as the inverse of the time since the last edge,
    /// so a transistor-level cell needs microseconds, not nanoseconds. The
    /// time step of this deck may grow to a thousandth of this rest.
    pub leakage_rest_ps: f64,
    /// The resistance in ohms of the pull on a three-state output while its
    /// enable and disable arcs are measured. It sets the disable delay, and
    /// must be weak against the driver: the output starts each release
    /// within 5 % of the supply of the rail it drives.
    pub pull_ohms: f64,
}

impl<'a> Ngspice<'a> {
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            step_ps: 0.1,
            settle_ps: 500.0,
            rest_ps: 2000.0,
            leakage_rest_ps: 1e8,
            pull_ohms: 1e5,
        }
    }

    fn deck_body(&self, cell: &Cell, corner: Corner, p: &Stimulus, prefix: &str) -> String {
        // Start at the DC operating point, with a short flat lead-in.
        let start = LEAD_IN_PS;
        let end = start + p.ramp_ps;
        // A release also takes the pull's time constant with the load, in
        // ohms times fF, a thousandth of which is ps.
        let release = p.pull.is_some_and(|pull| pull.release);
        let until = end
            + self.settle_ps
            + if release {
                self.pull_ohms * p.load_ff / 1000.0
            } else {
                0.0
            };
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
            for (j, pin) in cell.pins.iter().enumerate() {
                if p.also_loaded.contains(&pin.name.as_str()) {
                    writeln!(deck, "C{prefix}load{j} {prefix}unused{j} 0 {}f", p.load_ff).unwrap();
                }
            }
        }
        if let Some(pull) = p.pull {
            let rail = if pull.to_supply { &supply } else { "0" };
            writeln!(deck, "R{prefix}pull {output} {rail} {}", self.pull_ohms).unwrap();
            writeln!(deck, ".meas tran initial FIND v({output}) AT={start}p").unwrap();
        }
        let high_apart = |name: &str| p.high_apart && name != p.input && p.high.contains(&name);
        for (j, pin) in cell.pins.iter().enumerate() {
            if high_apart(&pin.name) {
                writeln!(
                    deck,
                    "V{prefix}high{j} {prefix}high{j} 0 {}",
                    corner.voltage
                )
                .unwrap();
            }
        }
        write!(deck, "X{prefix}cell").unwrap();
        for (j, pin) in cell.pins.iter().enumerate() {
            if pin.name == p.input {
                write!(deck, " {input}").unwrap();
            } else if pin.name == p.output {
                write!(deck, " {output}").unwrap();
            } else if pin.direction == Direction::Output {
                write!(deck, " {prefix}unused{j}").unwrap();
            } else if high_apart(&pin.name) {
                write!(deck, " {prefix}high{j}").unwrap();
            } else if p.high.contains(&pin.name.as_str()) {
                write!(deck, " {supply}").unwrap();
            } else {
                deck.push_str(" 0");
            }
        }
        writeln!(deck, " {supply} 0 {}", cell.name).unwrap();
        let edge = p.output_edge;
        // The enable edge can couple the output past the release level
        // before the driver lets go, so a release takes the last crossing.
        let crossing = if release { "LAST" } else { "1" };
        writeln!(
            deck,
            ".meas tran delay TRIG v({input}) VAL={} {}=1 TARG v({output}) VAL={} {edge}={crossing}",
            p.input_v, p.input_edge, p.output_v
        )
        .unwrap();
        if !release {
            writeln!(
                deck,
                ".meas tran slew TRIG v({output}) VAL={} {edge}=1 TARG v({output}) VAL={} {edge}=1",
                p.slew_from_v, p.slew_to_v
            )
            .unwrap();
        } else {
            // The last solver point can fall short of the stop time.
            writeln!(
                deck,
                ".meas tran final FIND v({output}) AT={}p",
                until - step
            )
            .unwrap();
        }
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
    // At ngspice's default tolerance the transient can drift from that point
    // by more than the leakage of a transistor-level cell.
    fn leakage_body(&self, cell: &Cell, corner: Corner, high: &[&str], prefix: &str) -> String {
        let supply = format!("{prefix}supply");
        let mut deck = format!(
            "chronos leakage characterization\n{}\n.temp {}\n.options reltol=1e-5\nV{prefix}dd {supply} 0 {}\n",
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

    // A released output tied to a rail, or ramped to it from the other.
    // With `ramp_ps` the deck reads the charge of the output's source, and
    // without it the supply current of the operating point.
    fn held_body(
        &self,
        cell: &Cell,
        corner: Corner,
        state: &Held<'_>,
        ramp_ps: Option<f64>,
        prefix: &str,
    ) -> String {
        let supply = format!("{prefix}supply");
        let output = format!("{prefix}out");
        let mut deck = format!(
            "chronos released-output characterization\n{}\n.temp {}\n.options reltol=1e-5\nV{prefix}dd {supply} 0 {}\n",
            self.source, corner.temperature, corner.voltage
        );
        if let Some(ramp_ps) = ramp_ps {
            let (from, to) = if state.output_high {
                (0.0, corner.voltage)
            } else {
                (corner.voltage, 0.0)
            };
            writeln!(
                deck,
                "V{output} {output} 0 PWL(0 {from} {LEAD_IN_PS}p {from} {}p {to})",
                LEAD_IN_PS + ramp_ps
            )
            .unwrap();
        }
        write!(deck, "X{prefix}cell").unwrap();
        for pin in &cell.pins {
            if pin.name == state.output {
                match ramp_ps {
                    Some(_) => write!(deck, " {output}").unwrap(),
                    None if state.output_high => write!(deck, " {supply}").unwrap(),
                    None => deck.push_str(" 0"),
                }
            } else if state.high.contains(&pin.name.as_str()) {
                write!(deck, " {supply}").unwrap();
            } else {
                deck.push_str(" 0");
            }
        }
        writeln!(deck, " {supply} 0 {}", cell.name).unwrap();
        let (until, step) = match ramp_ps {
            Some(ramp_ps) => {
                let until = LEAD_IN_PS + ramp_ps + self.settle_ps;
                let step = self.step_ps.min(ramp_ps / 100.0);
                // The source current at the operating point before the ramp
                // and once settled after it is conduction, not charge.
                writeln!(
                    deck,
                    ".meas tran charge INTEG i(V{output}) FROM=0 TO={until}p\n\
                     .meas tran before FIND i(V{output}) AT={}p\n\
                     .meas tran after FIND i(V{output}) AT={}p",
                    LEAD_IN_PS / 2.0,
                    until - step
                )
                .unwrap();
                (until, step)
            }
            None => {
                let until = OPERATING_POINT_PS;
                writeln!(
                    deck,
                    ".meas tran leakage AVG i(V{prefix}dd) FROM=0 TO={until}p"
                )
                .unwrap();
                (until, until / 10.0)
            }
        };
        writeln!(deck, ".tran {step}p {until}p 0 {step}p").unwrap();
        deck
    }

    // Run one held deck per state and `read` each log. A state naming
    // anything but an output and inputs of the cell would leave its deck
    // probing nothing.
    fn held(
        &self,
        cell: &Cell,
        corner: Corner,
        states: &[Held<'_>],
        ramp_ps: Option<f64>,
        read: impl Fn(&str) -> Option<f64>,
    ) -> Result<Vec<f64>, Error> {
        identifier(&cell.name)?;
        self.check()?;
        let is = |name: &str, direction| {
            cell.pins
                .iter()
                .any(|pin| pin.name == name && pin.direction == direction)
        };
        for state in states {
            if !is(state.output, Direction::Output) {
                return Err(Error::Invalid(format!(
                    "{}: held pin {} is not an output",
                    cell.name, state.output
                )));
            }
            if let Some(name) = state.high.iter().find(|name| !is(name, Direction::Input)) {
                return Err(Error::Invalid(format!(
                    "{}: high pin {name} is not an input",
                    cell.name
                )));
            }
        }
        let Some(first) = states.first() else {
            return Ok(Vec::new());
        };
        let prefix =
            self.testbench_prefix(self.held_body(cell, corner, first, ramp_ps, "probe_"))?;
        states
            .iter()
            .map(|state| {
                let log = execute(self.held_body(cell, corner, state, ramp_ps, &prefix))?;
                read(&log).ok_or_else(|| {
                    Error::Measurement(format!(
                        "{} {state:?}: missing or invalid measurement",
                        cell.name
                    ))
                })
            })
            .collect()
    }

    // One resting state of a sequential cell. The cell starts at its
    // operating point and an initializing capture stores `state_high`, as in
    // the capture decks. The clock then returns and, when the state rests
    // at the active level, captures the same bit again, so that the stored
    // bit is set wherever the clock rests. Last, the data takes its level:
    // the cell holds the stored bit against it. For a latch the clock is
    // the enable and its active edge the opening one: the initializing edge
    // opens the latch to `state_high`, the return closes it on that bit,
    // and an open rest opens it again with the data already at the bit.
    // After the settling time the
    // cell rests `rest_ps`, and the supply current is averaged over the
    // latter half of that rest, by which time the charge an edge left on the
    // cell's nodes has returned to the supply.
    fn resting_body(
        &self,
        cell: &Cell,
        corner: Corner,
        r: &Rest<'_>,
        toggle: Option<&Toggle<'_>>,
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
        // A toggle follows a short rest; a leakage reading needs a long one.
        let rest_ps = if toggle.is_some() {
            self.rest_ps
        } else {
            self.leakage_rest_ps
        };
        let rested = last + self.settle_ps + rest_ps;
        let mut step = self.step_ps.min(r.clock_ramp_ps / 100.0);
        if steps {
            step = step.min(r.data_ramp_ps / 100.0);
        }
        // A toggle follows the resting state: the start and end of each of
        // its two ramps.
        let mut until = rested;
        let mut ramps = [(0.0, 0.0); 2];
        if let Some(toggle) = toggle {
            for (window, ramp_ps) in ramps.iter_mut().zip(toggle.ramps_ps) {
                *window = (until, until + ramp_ps);
                until += ramp_ps + toggle.settle_ps + self.settle_ps;
                step = step.min(ramp_ps / 100.0);
            }
        }
        // The source of the toggled pin leaves `from` and returns to it.
        let toggled = |points: &mut Vec<(f64, f64)>, from: f64| {
            let to = volts - from;
            for ((start, end), (from, to)) in ramps.into_iter().zip([(from, to), (to, from)]) {
                points.extend([(start, from), (end, to)]);
            }
        };
        if toggle.is_some_and(|toggle| toggle.pin == r.data) {
            toggled(&mut transitions, data_to);
        }
        if toggle.is_some_and(|toggle| toggle.pin == r.clock) {
            toggled(&mut edges, level(r.clock_high));
        }
        let supply = format!("{prefix}supply");
        let clock = format!("{prefix}ck");
        let data = format!("{prefix}d");
        let mut deck = format!(
            "chronos resting-state characterization\n{}\n.temp {}\nV{prefix}dd {supply} 0 {volts}\n",
            self.source, corner.temperature
        );
        // The charge of one edge is a few femtocoulombs, and at ngspice's
        // default tolerance the resting current can drift by more than the
        // leakage of a transistor-level cell.
        deck.push_str(".options reltol=1e-5\n");
        writeln!(
            deck,
            "V{clock} {clock} 0 PWL({})\nV{data} {data} 0 PWL({})",
            pwl(&clock, &edges)?,
            pwl(&data, &transitions)?
        )
        .unwrap();
        let resets: Vec<_> = r
            .resets
            .iter()
            .enumerate()
            .map(|(index, &(name, high))| (name, reset_node(prefix, index), high))
            .collect();
        for (name, node, high) in &resets {
            let waveform = if toggle.is_some_and(|toggle| toggle.pin == *name) {
                let mut points = vec![(0.0, level(*high))];
                toggled(&mut points, level(*high));
                format!("PWL({})", pwl(node, &points)?)
            } else {
                level(*high).to_string()
            };
            writeln!(deck, "V{node} {node} 0 {waveform}").unwrap();
        }
        let nodes: Vec<_> = resets
            .iter()
            .map(|(name, node, _)| (*name, node.as_str()))
            .collect();
        let mut outputs = Vec::new();
        write!(deck, "X{prefix}cell").unwrap();
        for (j, pin) in cell.pins.iter().enumerate() {
            if pin.name == r.clock {
                write!(deck, " {clock}").unwrap();
            } else if pin.name == r.data {
                write!(deck, " {data}").unwrap();
            } else if let Some((_, node)) = nodes.iter().find(|(name, _)| *name == pin.name) {
                write!(deck, " {node}").unwrap();
            } else if pin.direction == Direction::Output {
                let node = format!("{prefix}out{j}");
                write!(deck, " {node}").unwrap();
                outputs.push(node);
            } else {
                deck.push_str(" 0");
            }
        }
        writeln!(deck, " {supply} 0 {}", cell.name).unwrap();
        if let Some(toggle) = toggle {
            for (i, node) in outputs.iter().enumerate() {
                if toggle.load_ff > 0.0 {
                    writeln!(deck, "C{prefix}load{i} {node} 0 {}f", toggle.load_ff).unwrap();
                }
                // The level before the first edge and after each of the
                // two, and the excursion from the first edge on.
                let [(first, _), (second, _)] = ramps;
                let last = until - step;
                writeln!(
                    deck,
                    ".meas tran before{i} FIND v({node}) AT={first}p\n\
                     .meas tran between{i} FIND v({node}) AT={second}p\n\
                     .meas tran after{i} FIND v({node}) AT={last}p"
                )
                .unwrap();
                for (phase, from, to) in [(0, first, second), (1, second, until)] {
                    writeln!(
                        deck,
                        ".meas tran min{i}_{phase} MIN v({node}) FROM={from}p TO={to}p\n\
                         .meas tran max{i}_{phase} MAX v({node}) FROM={from}p TO={to}p"
                    )
                    .unwrap();
                }
            }
            let [(first, _), (second, _)] = ramps;
            writeln!(
                deck,
                ".meas tran e_out INTEG i(V{prefix}dd) FROM={first}p TO={second}p\n\
                 .meas tran e_back INTEG i(V{prefix}dd) FROM={second}p TO={until}p\n\
                 .tran {step}p {until}p 0 {step}p"
            )
            .unwrap();
            return Ok(deck);
        }
        let window = format!("FROM={}p TO={until}p", until - rest_ps / 2.0);
        for (i, node) in outputs.iter().enumerate() {
            writeln!(deck, ".meas tran min{i} MIN v({node}) {window}").unwrap();
            writeln!(deck, ".meas tran max{i} MAX v({node}) {window}").unwrap();
        }
        writeln!(
            deck,
            ".meas tran resting AVG i(V{prefix}dd) {window}\n.tran {step}p {until}p 0 {}p",
            step.max(rest_ps / 1000.0)
        )
        .unwrap();
        Ok(deck)
    }

    fn capture_body(
        &self,
        cell: &Cell,
        corner: Corner,
        c: &Capture,
        controls: &Controls<'_>,
        reset_index: Option<usize>,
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
        // the other over one ramp; one the capture does not name rests
        // inactive.
        let resets: Vec<_> = controls
            .pins
            .iter()
            .enumerate()
            .map(|(index, &(pin, active_high))| (pin, reset_node(prefix, index), active_high))
            .collect();
        let nodes: Vec<_> = resets
            .iter()
            .map(|(name, node, _)| (*name, node.as_str()))
            .collect();
        for (name, node, active_high) in &resets {
            let asserted = if *active_high { volts } else { 0.0 };
            let inactive = volts - asserted;
            let waveform = match c.reset.filter(|reset| reset.pin().0 == *name) {
                Some(Reset::Released {
                    release_at_ps,
                    ramp_ps,
                    ..
                }) => {
                    let mut points = vec![(0.0, asserted)];
                    ramp(
                        &mut points,
                        release_at_ps,
                        lead(if *active_high { Fall } else { Rise }),
                        asserted,
                        inactive,
                        ramp_ps,
                    );
                    format!("PWL({})", pwl(node, &points)?)
                }
                Some(Reset::Asserted { .. }) => format!("{asserted}"),
                _ => format!("{inactive}"),
            };
            writeln!(deck, "V{node} {node} 0 {waveform}").unwrap();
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
        instance(&mut deck, cell, prefix, c.clock, c.data, c.output, &nodes);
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
            ("q_ck", clock.as_str(), Some((clock_from, clock_to))),
            ("q_d", data.as_str(), data_window),
            (
                "q_r",
                reset_index.map_or("", |i| resets[i].1.as_str()),
                release,
            ),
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

    // One assertion of the asynchronous pin, the clock at rest after the
    // initializing capture. The delay runs from the crossing of the
    // assertion to the output's.
    fn assertion_body(
        &self,
        cell: &Cell,
        corner: Corner,
        a: &Assertion,
        controls: &Controls<'_>,
        primary: usize,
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
        // The pin asserts its reset at one rail, from the other over one
        // ramp. A second asserting pin crosses its own threshold at the
        // same time. Every other asynchronous pin rests inactive.
        let assertion = if a.active_high { Rise } else { Fall };
        let assert_start = a.assert_at_ps - lead(assertion) * a.ramp_ps;
        let mut nodes = Vec::new();
        for (index, &(pin, active_high)) in controls.pins.iter().enumerate() {
            let node = reset_node(prefix, index);
            let asserted = if active_high { volts } else { 0.0 };
            let inactive = volts - asserted;
            let source = if index == primary || a.asserted.is_some_and(|(name, _)| name == pin) {
                let mut points = vec![(0.0, inactive)];
                ramp(
                    &mut points,
                    a.assert_at_ps,
                    lead(if active_high { Rise } else { Fall }),
                    inactive,
                    asserted,
                    a.ramp_ps,
                );
                format!("PWL({})", pwl(&node, &points)?)
            } else {
                format!("{inactive}")
            };
            writeln!(deck, "V{node} {node} 0 {source}").unwrap();
            nodes.push((pin, node));
        }
        let reset = &nodes[primary].1;
        if a.load_ff > 0.0 {
            writeln!(deck, "C{prefix}load {output} 0 {}f", a.load_ff).unwrap();
            if a.load_all_outputs {
                for (j, pin) in cell.pins.iter().enumerate() {
                    if pin.direction == Direction::Output && pin.name != a.output {
                        writeln!(deck, "C{prefix}load{j} {prefix}unused{j} 0 {}f", a.load_ff)
                            .unwrap();
                    }
                }
            }
        }
        instance(&mut deck, cell, prefix, a.clock, a.data, a.output, &nodes);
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
            ".meas tran e_a INTEG i(V{prefix}dd) FROM={assert_start}p TO={end}p"
        )
        .unwrap();
        writeln!(
            deck,
            ".meas tran initial FIND v({output}) AT={assert_start}p"
        )
        .unwrap();
        // The last solver point can fall short of the stop time. For the
        // simultaneous level check, allow the full settling interval and
        // run one step past the sample. Single-pin arc decks keep their
        // original measurement window.
        let (sample, stop) = if a.asserted.is_some() {
            (end, end + step)
        } else {
            (end - step, end)
        };
        writeln!(deck, ".meas tran final FIND v({output}) AT={sample}p").unwrap();
        writeln!(deck, ".tran {step}p {stop}p 0 {step}p").unwrap();
        Ok(deck)
    }

    fn check(&self) -> Result<(), Error> {
        if !self.step_ps.is_finite()
            || self.step_ps <= 0.0
            || !self.settle_ps.is_finite()
            || self.settle_ps <= 0.0
            || !self.rest_ps.is_finite()
            || self.rest_ps <= 0.0
            || !self.leakage_rest_ps.is_finite()
            || self.leakage_rest_ps <= 0.0
            || !self.pull_ohms.is_finite()
            || self.pull_ohms <= 0.0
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
        probe.push_str(".control\nlisting deck\nquit\n.endc\n");
        let log = execute(probe)?;
        unused_prefix(&log)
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
    let lead = |edge: Transition| ramp_lead(edge, c.rise_v, c.fall_v, volts);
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

/// Append the instance of a sequential cell to `deck`: the Liberty pins
/// `clock`, `data` and `output` on the testbench nodes of `prefix`, each
/// asynchronous pin in `resets` on the node beside it, every other output
/// on a spare node and every other input grounded, then supply and ground.
fn instance(
    deck: &mut String,
    cell: &Cell,
    prefix: &str,
    clock: &str,
    data: &str,
    output: &str,
    resets: &[(&str, impl std::fmt::Display)],
) {
    write!(deck, "X{prefix}cell").unwrap();
    for (j, pin) in cell.pins.iter().enumerate() {
        if pin.name == clock {
            write!(deck, " {prefix}ck").unwrap();
        } else if pin.name == data {
            write!(deck, " {prefix}d").unwrap();
        } else if pin.name == output {
            write!(deck, " {prefix}q").unwrap();
        } else if let Some((_, node)) = resets.iter().find(|(name, _)| *name == pin.name) {
            write!(deck, " {node}").unwrap();
        } else if pin.direction == Direction::Output {
            write!(deck, " {prefix}unused{j}").unwrap();
        } else {
            deck.push_str(" 0");
        }
    }
    writeln!(deck, " {prefix}supply 0 {}", cell.name).unwrap();
}

/// Resolve requests to the cell's declared clear and preset before the
/// backend starts ngspice, including for the listing-only probe.
struct Controls<'a> {
    cell: &'a Cell,
    pins: Vec<(&'a str, bool)>,
}

impl<'a> Controls<'a> {
    fn new(cell: &'a Cell) -> Result<Self, Error> {
        Ok(Self {
            cell,
            pins: control_pins(cell)?,
        })
    }

    fn check_terminals(&self, clock: &str, data: &str, output: Option<&str>) -> Result<(), Error> {
        let cell = self.cell;
        if clock == data {
            return Err(Error::Invalid(format!(
                "{}: clock and data share pin {clock}",
                cell.name
            )));
        }
        let inputs = [
            ("clock", clock, Direction::Input),
            ("data", data, Direction::Input),
        ];
        for (role, name, direction) in inputs
            .into_iter()
            .chain(output.map(|pin| ("output", pin, Direction::Output)))
        {
            if self.pins.iter().any(|&(pin, _)| pin == name) {
                return Err(Error::Invalid(format!(
                    "{}: {role} shares asynchronous pin {name}",
                    cell.name
                )));
            }
            if cell.pin(name).is_none_or(|pin| pin.direction != direction) {
                return Err(Error::Invalid(format!(
                    "{}: {role} pin {name} must have direction {direction:?}",
                    cell.name
                )));
            }
        }
        Ok(())
    }

    fn index(&self, name: &str) -> Result<usize, Error> {
        self.pins
            .iter()
            .position(|&(pin, _)| pin == name)
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "{}: {name} is not a declared clear or preset pin",
                    self.cell.name
                ))
            })
    }

    fn active_index(&self, (name, active_high): (&str, bool)) -> Result<usize, Error> {
        let index = self.index(name)?;
        if self.pins[index].1 != active_high {
            return Err(Error::Invalid(format!(
                "{}: active polarity of {name} disagrees with its declaration",
                self.cell.name
            )));
        }
        Ok(index)
    }

    fn assertion_index(&self, a: &Assertion<'_>) -> Result<usize, Error> {
        self.check_terminals(a.clock, a.data, Some(a.output))?;
        let primary = self.active_index((a.pin, a.active_high))?;
        if let Some(second) = a.asserted {
            if second.0 == a.pin {
                return Err(self.repeated(a.pin));
            }
            self.active_index(second)?;
        }
        Ok(primary)
    }

    fn repeated(&self, name: &str) -> Error {
        Error::Invalid(format!(
            "{}: repeated asynchronous pin {name}",
            self.cell.name
        ))
    }

    fn check_rest(&self, r: &Rest<'_>) -> Result<(), Error> {
        self.check_terminals(r.clock, r.data, None)?;
        for (i, &(name, _)) in r.resets.iter().enumerate() {
            self.index(name)?;
            if r.resets[..i].iter().any(|&(pin, _)| pin == name) {
                return Err(self.repeated(name));
            }
        }
        for &(name, _) in &self.pins {
            if !r.resets.iter().any(|&(pin, _)| pin == name) {
                return Err(Error::Invalid(format!(
                    "{}: missing resting level for {name}",
                    self.cell.name
                )));
            }
        }
        Ok(())
    }
}

// A distinct source for each asynchronous pin, keeping the existing name
// for the first (and hence for every single-control deck).
fn reset_node(prefix: &str, index: usize) -> String {
    if index == 0 {
        format!("{prefix}rst")
    } else {
        format!("{prefix}rst{index}")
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
        self.check()?;
        let Some(first) = points.first() else {
            return Ok(Vec::new());
        };
        let prefix = self.testbench_prefix(self.deck_body(cell, corner, first, "probe_"))?;
        points
            .iter()
            .map(|p| {
                let log = execute(self.deck_body(cell, corner, p, &prefix))?;
                let read = |key| {
                    measurement(&log, key).ok_or_else(|| {
                        Error::Measurement(format!("{} {p:?}: missing or invalid {key}", cell.name))
                    })
                };
                if let Some(pull) = p.pull {
                    // An enable starts at the pull's rail and a release at
                    // the rail it leaves: opposite to where the edge ends.
                    let initial = read("initial")?;
                    if !flop::at_rail(initial, other(p.output_edge), corner.voltage) {
                        return Err(Error::Measurement(format!(
                            "{} {p:?}: the output starts at {initial} V under {pull:?}",
                            cell.name
                        )));
                    }
                }
                let release = p.pull.is_some_and(|pull| pull.release);
                // The last crossing of a run that ends with the output back
                // on the driven side belongs to an excursion, not to the
                // release.
                if release {
                    let last = read("final")?;
                    let released = match p.output_edge {
                        Rise => last >= p.output_v,
                        Fall => last <= p.output_v,
                    };
                    if !released {
                        return Err(Error::Measurement(format!(
                            "{} {p:?}: the output ends at {last} V, not released; \
                             a longer settle_ps may reach the release",
                            cell.name
                        )));
                    }
                }
                Ok(Measurement {
                    delay_ps: read("delay")? * 1e12,
                    slew_ps: if release { 0.0 } else { read("slew")? * 1e12 },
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
                let log = execute(self.leakage_body(cell, corner, high, &prefix))?;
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

    fn held_leakage(
        &self,
        cell: &Cell,
        corner: Corner,
        states: &[Held<'_>],
    ) -> Result<Vec<f64>, Error> {
        // The supply current is negative while the source delivers.
        let amperes = self.held(cell, corner, states, None, |log| {
            measurement(log, "leakage")
        })?;
        Ok(amperes.into_iter().map(|a| -a).collect())
    }

    fn held_charge(
        &self,
        cell: &Cell,
        corner: Corner,
        ramp_ps: f64,
        states: &[Held<'_>],
    ) -> Result<Vec<f64>, Error> {
        // A linear ramp takes the conductive current from its value before
        // to its value after, so each holds for half the ramp.
        let before_s = (LEAD_IN_PS + ramp_ps / 2.0) * 1e-12;
        let after_s = (ramp_ps / 2.0 + self.settle_ps) * 1e-12;
        let coulombs = self.held(cell, corner, states, Some(ramp_ps), |log| {
            let conducted =
                measurement(log, "before")? * before_s + measurement(log, "after")? * after_s;
            Some(measurement(log, "charge")? - conducted)
        })?;
        Ok(coulombs.into_iter().map(|c| c * 1e15).collect())
    }

    fn capture(
        &self,
        cell: &Cell,
        corner: Corner,
        captures: &[Capture],
    ) -> Result<Vec<Outcome>, Error> {
        identifier(&cell.name)?;
        self.check()?;
        let controls = Controls::new(cell)?;
        let requests: Vec<_> = captures
            .iter()
            .map(|c| {
                controls.check_terminals(c.clock, c.data, Some(c.output))?;
                let index = c
                    .reset
                    .map(|reset| controls.active_index(reset.pin()))
                    .transpose()?;
                Ok((c, index))
            })
            .collect::<Result<_, Error>>()?;
        let Some(&(first, index)) = requests.first() else {
            return Ok(Vec::new());
        };
        let prefix = self.testbench_prefix(
            self.capture_body(cell, corner, first, &controls, index, "probe_")?,
        )?;
        requests
            .into_iter()
            .map(|(c, index)| {
                let log = execute(self.capture_body(cell, corner, c, &controls, index, &prefix)?)?;
                let supply = supply_windows(c, corner.voltage, c.horizon_ps + self.settle_ps);
                let (return_fc, return_rest) = match supply.returned {
                    Some(_) => (
                        measurement(&log, "e_ret").ok_or_else(|| {
                            Error::Measurement(format!(
                                "{} {c:?}: missing or invalid e_ret",
                                cell.name
                            ))
                        })?,
                        supply.returned_rest,
                    ),
                    None => (0.0, 0.0),
                };
                let measured_fc = measurement(&log, "e_ck").ok_or_else(|| {
                    Error::Measurement(format!("{} {c:?}: missing or invalid e_ck", cell.name))
                })?;
                Ok(Outcome {
                    // The supply current is negative while the source delivers.
                    supply_fc: [-return_fc * 1e15, -measured_fc * 1e15],
                    rest_ps: [return_rest, supply.measured_rest],
                    ..outcome(
                        &log,
                        cell,
                        c,
                        [
                            true,
                            c.data_at_ps.is_some(),
                            c.reset.is_some_and(|r| r.release().is_some()),
                        ],
                    )?
                })
            })
            .collect()
    }

    fn pulse(&self, cell: &Cell, corner: Corner, p: &PulseTrial) -> Result<[f64; 2], Error> {
        identifier(&cell.name)?;
        self.check()?;
        let controls = Controls::new(cell)?;
        controls.check_terminals(p.clock, p.data, Some(p.output))?;
        for (pin, wave) in [
            (p.clock, p.clock_pwl.as_slice()),
            (p.data, p.data_pwl.as_slice()),
        ] {
            if wave.first().is_none_or(|v| v.0 != 0.0)
                || wave.last().is_none_or(|v| v.0 > p.horizon_ps)
                || wave.iter().any(|v| !v.1.is_finite())
            {
                return Err(Error::Invalid(format!("pulse waveform for {pin}")));
            }
        }
        let clock = pwl(p.clock, &p.clock_pwl)?;
        let data = pwl(p.data, &p.data_pwl)?;
        let step = self.step_ps.min(p.max_step_ps);
        let end = p.horizon_ps + self.settle_ps;
        let probe_end = p.probe.end();
        if let PulseProbe::Hold { from_ps, .. } = p.probe {
            if !(0.0 <= from_ps && from_ps < probe_end) {
                return Err(Error::Invalid("pulse isolation window".into()));
            }
        }
        if !(p.max_step_ps.is_finite()
            && step > 0.0
            && probe_end > 0.0
            && probe_end < end - step
            && end.is_finite())
        {
            return Err(Error::Invalid("pulse measurement times".into()));
        }
        let body = |prefix: &str| {
            let supply = format!("{prefix}supply");
            let mut deck = format!(
                "chronos pulse width\n{}\n.temp {}\n.options reltol=1e-5\nV{prefix}dd {supply} 0 {}\nV{prefix}ck {prefix}ck 0 PWL({clock})\nV{prefix}d {prefix}d 0 PWL({data})\n",
                self.source, corner.temperature, corner.voltage
            );
            if p.load_ff > 0.0 {
                writeln!(deck, "C{prefix}load {prefix}q 0 {}f", p.load_ff).unwrap();
            }
            let inactive: Vec<_> = controls
                .pins
                .iter()
                .map(|&(pin, active_high)| (pin, if active_high { "0" } else { supply.as_str() }))
                .collect();
            instance(
                &mut deck, cell, prefix, p.clock, p.data, p.output, &inactive,
            );
            match p.probe {
                PulseProbe::Initial(at) => {
                    writeln!(deck, ".meas tran probe FIND v({prefix}q) AT={at}p")
                }
                PulseProbe::Hold {
                    high,
                    from_ps,
                    until_ps,
                } => {
                    let extremum = if high { "MIN" } else { "MAX" };
                    writeln!(
                        deck,
                        ".meas tran probe {extremum} v({prefix}q) FROM={from_ps}p TO={until_ps}p"
                    )
                }
            }
            .unwrap();
            writeln!(
                deck,
                ".meas tran final FIND v({prefix}q) AT={}p",
                end - step
            )
            .unwrap();
            writeln!(deck, ".tran {step}p {end}p 0 {step}p").unwrap();
            deck
        };
        let prefix = self.testbench_prefix(body("probe_"))?;
        let log = execute(body(&prefix))?;
        let read = |name| {
            measurement(&log, name).ok_or_else(|| {
                Error::Measurement(format!(
                    "{}/{}: missing or invalid pulse {name}",
                    cell.name, p.clock
                ))
            })
        };
        Ok([read("probe")?, read("final")?])
    }

    fn assert(
        &self,
        cell: &Cell,
        corner: Corner,
        assertions: &[Assertion],
    ) -> Result<Vec<Outcome>, Error> {
        identifier(&cell.name)?;
        self.check()?;
        let controls = Controls::new(cell)?;
        let requests: Vec<_> = assertions
            .iter()
            .map(|a| Ok((a, controls.assertion_index(a)?)))
            .collect::<Result<_, Error>>()?;
        let Some(&(first, primary)) = requests.first() else {
            return Ok(Vec::new());
        };
        let prefix = self.testbench_prefix(
            self.assertion_body(cell, corner, first, &controls, primary, "probe_")?,
        )?;
        requests
            .into_iter()
            .map(|(a, primary)| {
                let log =
                    execute(self.assertion_body(cell, corner, a, &controls, primary, &prefix)?)?;
                let initial_v = measurement(&log, "initial").ok_or_else(|| {
                    Error::Measurement(format!(
                        "{} {a:?}: missing or invalid initial voltage",
                        cell.name
                    ))
                })?;
                // The clock only captures beforehand and the data never
                // moves: the assertion alone has a charge.
                let mut reading = outcome(&log, cell, a, [false, false, true])?;
                let charge_fc = measurement(&log, "e_a").ok_or_else(|| {
                    Error::Measurement(format!(
                        "{} {a:?}: missing or invalid supply charge",
                        cell.name
                    ))
                })? * 1e15;
                // The supply current is negative while the source delivers.
                reading.supply_fc = [0.0, -charge_fc];
                let lead = ramp_lead(
                    if a.active_high { Rise } else { Fall },
                    a.rise_v,
                    a.fall_v,
                    corner.voltage,
                );
                let ramp_end = a.assert_at_ps + (1.0 - lead) * a.ramp_ps;
                reading.rest_ps = [0.0, a.horizon_ps + self.settle_ps - ramp_end];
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

    fn resting(&self, cell: &Cell, corner: Corner, states: &[Rest<'_>]) -> Result<Vec<f64>, Error> {
        identifier(&cell.name)?;
        self.check()?;
        let Some(first) = states.first() else {
            return Ok(Vec::new());
        };
        let requests = resting_requests(cell, states.iter())?;
        let prefix =
            self.testbench_prefix(self.resting_body(cell, corner, first, None, "probe_")?)?;
        // A delayed internal clock can still be open when D changes. On a
        // failed measurement, allow one extra rest interval between ramps
        // and before sampling, then require the same rail checks again.
        let longer = Self {
            settle_ps: self.settle_ps + self.rest_ps,
            ..*self
        };
        requests
            .into_iter()
            .map(|(r, expected)| {
                let measure = |backend: &Self| {
                    let log = execute(backend.resting_body(cell, corner, r, None, &prefix)?)?;
                    resting_current(&log, &cell.name, &expected, r, corner.voltage)
                };
                match measure(self) {
                    Err(Error::Measurement(_)) => measure(&longer),
                    result => result,
                }
            })
            .collect()
    }

    fn toggle(
        &self,
        cell: &Cell,
        corner: Corner,
        toggles: &[Toggle<'_>],
    ) -> Result<Vec<Toggled>, Error> {
        identifier(&cell.name)?;
        self.check()?;
        let Some(first) = toggles.first() else {
            return Ok(Vec::new());
        };
        let requests = resting_requests(cell, toggles.iter().map(|toggle| &toggle.from))?;
        for (toggle, (_, outputs)) in toggles.iter().zip(&requests) {
            let r = &toggle.from;
            if toggle
                .outputs_after
                .is_some_and(|levels| levels.len() != outputs.len())
            {
                return Err(Error::Invalid(format!(
                    "{}: expected one level pair per output",
                    cell.name
                )));
            }
            if toggle.pin != r.data
                && toggle.pin != r.clock
                && !r.resets.iter().any(|&(pin, _)| pin == toggle.pin)
            {
                return Err(Error::Invalid(format!(
                    "{}: {} is neither the data, an asynchronous pin nor the clock \
                     of the state",
                    cell.name, toggle.pin
                )));
            }
            if !toggle
                .ramps_ps
                .iter()
                .chain([&toggle.settle_ps])
                .all(|ps| ps.is_finite() && *ps > 0.0)
                || !toggle.load_ff.is_finite()
                || toggle.load_ff < 0.0
            {
                return Err(Error::Invalid(format!("{}: {toggle:?}", cell.name)));
            }
        }
        let prefix = self.testbench_prefix(self.resting_body(
            cell,
            corner,
            &first.from,
            Some(first),
            "probe_",
        )?)?;
        // As for a resting state, allow a delayed internal clock one extra
        // rest interval before giving up.
        let longer = Self {
            settle_ps: self.settle_ps + self.rest_ps,
            ..*self
        };
        toggles
            .iter()
            .zip(requests)
            .map(|(toggle, (r, expected))| {
                let measure = |backend: &Self| {
                    let log =
                        execute(backend.resting_body(cell, corner, r, Some(toggle), &prefix)?)?;
                    toggled_charges(&log, &cell.name, &expected, toggle, corner.voltage).map(
                        |supply_fc| Toggled {
                            supply_fc,
                            // Each window runs from the start of its ramp.
                            rest_ps: [toggle.settle_ps + backend.settle_ps; 2],
                        },
                    )
                };
                match measure(self) {
                    Err(Error::Measurement(_)) => measure(&longer),
                    result => result,
                }
            })
            .collect()
    }
}

/// A resting state with the level each output must show in it.
type Expected<'r, 'c, 'p> = (&'r Rest<'p>, Vec<(&'c str, bool)>);

/// Check each resting state of a flip-flop or latch and find the level each output
/// must show in it.
fn resting_requests<'r, 'c, 'p: 'r>(
    cell: &'c Cell,
    states: impl Iterator<Item = &'r Rest<'p>>,
) -> Result<Vec<Expected<'r, 'c, 'p>>, Error> {
    // A flip-flop, or a latch with the enable as the clock of its
    // resting decks and its opening edge as the active one.
    let (group, variable1, variable2, clear, preset, var1, var2) = match cell.ff.as_ref() {
        Some(ff) => (
            "ff",
            &ff.variable1,
            &ff.variable2,
            &ff.clear,
            &ff.preset,
            ff.clear_preset_var1,
            ff.clear_preset_var2,
        ),
        None => match cell.latches.as_slice() {
            [latch] => (
                "latch",
                &latch.variable1,
                &latch.variable2,
                &latch.clear,
                &latch.preset,
                latch.clear_preset_var1,
                latch.clear_preset_var2,
            ),
            _ => {
                return Err(Error::Invalid(format!(
                    "{}: expected a flip-flop or a latch for resting leakage",
                    cell.name
                )))
            }
        },
    };
    let pins = cell
        .pins
        .iter()
        .filter(|pin| pin.direction == Direction::Output);
    let resets = resets(cell, clear.as_ref(), preset.as_ref(), var1, var2)?;
    let outputs = state_outputs(cell, group, variable1, variable2, resets.both, pins)?;
    if outputs.is_empty() {
        return Err(Error::Invalid(format!(
            "{}: no output shows the stored bit",
            cell.name
        )));
    }
    // The edge that opens a latch, whose open rest stores its data.
    // A cell with a flip-flop group takes the flip-flop's rests.
    let opening = cell
        .latches
        .first()
        .filter(|_| cell.ff.is_none())
        .map(|latch| {
            latch
                .enable
                .as_ref()
                .and_then(named_pin)
                .map(|(_, inverted)| !inverted)
                .ok_or_else(|| {
                    Error::Invalid(format!(
                        "{}: expected enable to name one enable pin",
                        cell.name
                    ))
                })
        })
        .transpose()?;
    // The level each output must show in a resting state: the stored
    // bit, or, with every asynchronous pin asserted, the level the
    // group states for both together.
    let controls = Controls::new(cell)?;
    states
        .map(|r| {
            controls.check_rest(r)?;
            let both = resets
                .both
                .filter(|_| controls.pins.iter().all(|pin| r.resets.contains(pin)));
            if let Some((forced, _)) = both.filter(|&(first, _)| first != r.state_high) {
                return Err(Error::Invalid(format!(
                    "{}: asserted clear and preset force {} to {forced}, requested {}",
                    cell.name, variable1, r.state_high
                )));
            }
            // An asserted pin holds a latch at its reset state at either
            // enable level: a pin alone forces the bit to its reset
            // state, and both to the level the group states for the
            // first variable. An open latch with no pin asserted stores
            // its data.
            if let Some(rises) = opening {
                let asserted: Vec<&ResetPin<'_>> = resets
                    .iter()
                    .filter(|reset| {
                        r.resets
                            .iter()
                            .any(|&(pin, high)| pin == reset.pin && high == reset.active_high)
                    })
                    .collect();
                let forced = match asserted.as_slice() {
                    [] => None,
                    [one] => Some(one.state_high),
                    _ => resets.both.map(|(first, _)| first),
                };
                if asserted.is_empty() && r.clock_high == rises && r.data_high != r.state_high {
                    return Err(Error::Invalid(format!(
                        "{}: an open latch stores its data, requested {} {} with D {}",
                        cell.name, variable1, r.state_high, r.data_high
                    )));
                }
                if forced.is_some_and(|forced| forced != r.state_high) {
                    let pins: Vec<&str> = asserted.iter().map(|reset| reset.pin).collect();
                    return Err(Error::Invalid(format!(
                        "{}: {} asserted holds the latch state at {}",
                        cell.name,
                        pins.join(" and "),
                        forced.expect("a forced state")
                    )));
                }
            }
            let expected = outputs
                .iter()
                .map(|output| {
                    let high = match output.both_high {
                        Some(high) if both.is_some() => high,
                        _ => r.state_high != output.inverting,
                    };
                    (output.pin, high)
                })
                .collect();
            Ok((r, expected))
        })
        .collect()
}

// Check the state over the same window as the supply measurement: each
// output must stay at the level expected of it. An output that reaches its
// rail only at the end cannot validate the whole average.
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
    for (i, &(pin, high)) in outputs.iter().enumerate() {
        let edge = if high { Rise } else { Fall };
        let min = read(&format!("min{i}"))?;
        let max = read(&format!("max{i}"))?;
        if !at_rail(min, edge, voltage) || !at_rail(max, edge, voltage) {
            let rail = if high { voltage } else { 0.0 };
            return Err(Error::Measurement(format!(
                "{cell}/{pin} {state:?}: measured {min}..{max} V during leakage, expected the {rail} V rail"
            )));
        }
    }
    // The supply current is negative while the source delivers.
    Ok(-read("resting")?)
}

// The supply charges of a toggle, in fC. Each output must show its level
// before the first edge and its requested level after each edge. Check the
// entire window for excursions when an edge should hold the output.
fn toggled_charges(
    log: &str,
    cell: &str,
    outputs: &[(&str, bool)],
    toggle: &Toggle<'_>,
    voltage: f64,
) -> Result<[f64; 2], Error> {
    let read = |key: &str| {
        measurement(log, key).ok_or_else(|| {
            Error::Measurement(format!("{cell} {toggle:?}: missing or invalid {key}"))
        })
    };
    for (i, &(pin, high)) in outputs.iter().enumerate() {
        let [middle, end] = toggle.outputs_after.map_or([high; 2], |outputs| outputs[i]);
        for (key, wanted) in [("before", high), ("between", middle), ("after", end)] {
            let reading = read(&format!("{key}{i}"))?;
            if !at_rail(reading, if wanted { Rise } else { Fall }, voltage) {
                return Err(Error::Measurement(format!(
                    "{cell}/{pin} {toggle:?}: the output did not hold the expected level {key} the edges ({reading} V)"
                )));
            }
        }
        for (phase, (from, to)) in [(high, middle), (middle, end)].into_iter().enumerate() {
            if from == to {
                let bound = if to { "min" } else { "max" };
                let worst = read(&format!("{bound}{i}_{phase}"))?;
                if (worst > voltage / 2.0) != to {
                    return Err(Error::Measurement(format!(
                        "{cell}/{pin} {toggle:?}: the output did not hold, it reached {worst} V"
                    )));
                }
            }
        }
    }
    // The supply current is negative while the source delivers.
    Ok([-read("e_out")? * 1e15, -read("e_back")? * 1e15])
}

// Characterization runs each cell synchronously on one worker. Counting the
// spawns on that worker includes every listing, measurement and retry
// without affecting other cells or the caller's simulator configuration.
thread_local! {
    static PROCESSES_STARTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn count_invocations<T>(measure: impl FnOnce() -> T) -> (T, usize) {
    let before = PROCESSES_STARTED.get();
    let result = measure();
    (result, PROCESSES_STARTED.get().wrapping_sub(before))
}

fn execute(mut deck: String) -> Result<String, Error> {
    deck.push_str(".end\n");
    let output = run(&deck).map_err(Error::SimulatorIo)?;
    Ok(simulator_log(&output)?.into_owned())
}

fn run(deck: &str) -> std::io::Result<Output> {
    let mut child = Command::new("ngspice")
        .args(["-n", "-b"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    PROCESSES_STARTED.set(PROCESSES_STARTED.get().wrapping_add(1));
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
        supply_fc: [0.0; 2],
        rest_ps: [0.0; 2],
    })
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
            resets: Vec::new(),
        };
        let read =
            |log: &str| resting_current(log, "DFF", &[("Q", true), ("QN", false)], &state, 1.2);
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
