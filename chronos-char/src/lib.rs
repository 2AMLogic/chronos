//! Characterize scalar combinational cells from a Liberty skeleton and SPICE.
//!
//! [`characterize`] discovers arcs by evaluating the pin functions. For each
//! output edge and grid point it keeps the largest delay over all sensitizing
//! side inputs, with that same measurement's slew. A tie keeps the first
//! state in ascending binary order, the first input being the low bit.
//! The runner is separate from the timing engine. See the crate README for
//! the SPICE interface, measurement conventions and reproducible comparisons.

mod arcs;
mod ngspice;
mod write;

pub use ngspice::Ngspice;

use std::collections::BTreeMap;
use std::fmt;

use chronos::liberty::{
    parse, Cell, Group, Item, LibertyError, Library, SlewThresholds, TimingSense,
};
use chronos::sta::Transition::{self, Fall, Rise};

/// The process model is supplied by the simulator's input deck.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// Supply voltage in volts.
    pub voltage: f64,
    /// Temperature in degrees Celsius.
    pub temperature: f64,
}

/// Both axes must be strictly increasing, with at least two points.
pub struct Sweep<'a> {
    pub corner: Corner,
    /// Input transitions in the library's slew convention, in ps.
    pub slews_ps: &'a [f64],
    /// External capacitive loads in fF.
    pub loads_ff: &'a [f64],
}

/// One full-swing linear ramp and the voltages at which to measure it.
#[derive(Debug)]
pub struct Stimulus<'a> {
    pub input: &'a str,
    pub output: &'a str,
    /// Side inputs tied to supply. Other side inputs are grounded.
    pub high: &'a [&'a str],
    pub input_edge: Transition,
    pub output_edge: Transition,
    /// Full rail-to-rail duration, in ps.
    pub ramp_ps: f64,
    pub load_ff: f64,
    pub input_v: f64,
    pub output_v: f64,
    /// The first and last slew crossings in time order.
    pub slew_from_v: f64,
    pub slew_to_v: f64,
}

/// One transient measurement, before applying the library's slew derate.
#[derive(Debug, Clone, Copy)]
pub struct Measurement {
    pub delay_ps: f64,
    pub slew_ps: f64,
    /// Signed integral of the switching source current, in femtocoulombs.
    pub charge_fc: f64,
}

/// Simulate independent transitions. Return one measurement per stimulus,
/// in request order, or an error if any measurement cannot be made.
pub trait Simulator {
    /// Check that each Liberty cell can select a distinct model in this backend.
    fn validate_cells(&self, _cells: &[Cell]) -> Result<(), Error> {
        Ok(())
    }

    fn simulate(
        &self,
        cell: &Cell,
        corner: Corner,
        points: &[Stimulus],
    ) -> Result<Vec<Measurement>, Error>;
}

/// Characterization is all-or-nothing. No missing measurement is interpolated.
#[derive(Debug)]
pub enum Error {
    Liberty(Box<LibertyError>),
    Invalid(String),
    UnusedInput { cell: String, pin: String },
    AmbiguousSubcircuit(String),
    Simulation(String),
    Measurement(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Liberty(e) => e.fmt(f),
            Self::Invalid(s) => write!(f, "invalid characterization input: {s}"),
            Self::UnusedInput { cell, pin } => {
                write!(f, "no output of {cell} depends on input {pin}")
            }
            Self::AmbiguousSubcircuit(name) => {
                write!(
                    f,
                    "ambiguous ngspice subcircuit {name:?} (names are case-insensitive)"
                )
            }
            Self::Simulation(s) => write!(f, "simulation failed: {s}"),
            Self::Measurement(s) => write!(f, "measurement failed: {s}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<LibertyError> for Error {
    fn from(e: LibertyError) -> Self {
        Self::Liberty(Box::new(e))
    }
}

// Liberty Reference Manual R-2020.09, ch. 2, library group. The engine
// already reads the slew thresholds. Delay thresholds are in the AST only.
struct Thresholds {
    slew: SlewThresholds,
    input_rise: f64,
    input_fall: f64,
    output_rise: f64,
    output_fall: f64,
}

impl Thresholds {
    fn read(group: &Group, slew: SlewThresholds) -> Result<Self, Error> {
        let read = |name: &str| {
            let mut value = None;
            for item in &group.items {
                match item {
                    Item::Attr(a) if a.name == name && value.is_none() => {
                        value = a
                            .value
                            .unquoted()
                            .parse::<f64>()
                            .ok()
                            .filter(|v| *v > 0.0 && *v < 100.0);
                        if value.is_none() {
                            return Err(Error::Invalid(name.into()));
                        }
                    }
                    Item::Attr(a) if a.name == name => return Err(Error::Invalid(name.into())),
                    Item::ComplexAttr(a) if a.name == name => {
                        return Err(Error::Invalid(name.into()))
                    }
                    _ => {}
                }
            }
            Ok(value.unwrap_or(50.0))
        };
        Ok(Self {
            slew,
            input_rise: read("input_threshold_pct_rise")?,
            input_fall: read("input_threshold_pct_fall")?,
            output_rise: read("output_threshold_pct_rise")?,
            output_fall: read("output_threshold_pct_fall")?,
        })
    }

    fn slew_window(&self, edge: Transition) -> (f64, f64) {
        let s = self.slew;
        match edge {
            Rise => (
                s.lower_rise.min(s.upper_rise),
                s.lower_rise.max(s.upper_rise),
            ),
            Fall => (
                s.lower_fall.max(s.upper_fall),
                s.lower_fall.min(s.upper_fall),
            ),
        }
    }
}

struct Timing<'a> {
    input: &'a str,
    output: &'a str,
    sense: TimingSense,
    // Pairs of output rise and fall in row-major order.
    values: Vec<Measurement>,
}

fn identifier(name: &str) -> Result<(), Error> {
    if name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "expected a simple identifier, got {name:?}"
        )))
    }
}

/// Characterize every cell in a table-free Liberty skeleton and return
/// one Liberty file in ps and fF. Use the six unit declarations required
/// by [`Library::from_ast`], simple identifiers and up to 12 inputs per cell.
/// All output functions must depend only on scalar inputs.
///
/// Returns an error on unsupported cells, bad axes, unused inputs or any
/// failed simulation or measurement.
pub fn characterize(
    skeleton: &str,
    sweep: &Sweep,
    simulator: &impl Simulator,
) -> Result<String, Error> {
    let corner = sweep.corner;
    if !corner.voltage.is_finite() || corner.voltage <= 0.0 || !corner.temperature.is_finite() {
        return Err(Error::Invalid("corner".into()));
    }
    for (name, axis) in [
        ("input slews", sweep.slews_ps),
        ("output loads", sweep.loads_ff),
    ] {
        if axis.len() < 2
            || axis.iter().any(|x| !x.is_finite() || *x < 0.0)
            || axis.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(Error::Invalid(name.into()));
        }
    }
    if sweep.slews_ps[0] == 0.0 {
        return Err(Error::Invalid("zero input slew".into()));
    }
    let ast = parse(skeleton).map_err(LibertyError::from)?;
    let library = Library::from_ast(&ast)?;
    let root = groups(&ast.items, "library")
        .next()
        .expect("validated library");
    identifier(&library.name)?;
    if library.cells.is_empty() {
        return Err(Error::Invalid("no cells".into()));
    }
    simulator.validate_cells(&library.cells)?;
    let thresholds = Thresholds::read(root, library.slew_thresholds)?;
    let mut text = write::header(&library.name, sweep, &thresholds);
    for (cell, group) in library.cells.iter().zip(groups(&root.items, "cell")) {
        let job = Job {
            cell,
            sweep,
            thresholds: &thresholds,
            simulator,
        };
        job.characterize_cell(&mut text, group)?;
    }
    text.push_str("}\n");
    Ok(text)
}

fn groups<'a>(items: &'a [Item<'a>], name: &'static str) -> impl Iterator<Item = &'a Group<'a>> {
    items.iter().filter_map(move |item| match item {
        Item::Group(group) if group.name == name => Some(group),
        _ => None,
    })
}

struct Job<'a> {
    cell: &'a Cell,
    sweep: &'a Sweep<'a>,
    thresholds: &'a Thresholds,
    simulator: &'a dyn Simulator,
}

impl Job<'_> {
    fn characterize_cell(&self, text: &mut String, group: &Group) -> Result<(), Error> {
        let cell = self.cell;
        let arcs::Plan { inputs, arcs } = arcs::plan(cell, group)?;
        let mut caps = BTreeMap::new();
        let mut timings = Vec::new();
        for (output, arc) in arcs {
            let input = inputs[arc.input];
            let mut timing = Timing {
                input,
                output,
                sense: arc.sense,
                values: Vec::new(),
            };
            for state in arc.states {
                let high: Vec<_> = inputs
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &pin)| (state.high & (1 << i) != 0).then_some(pin))
                    .collect();
                let points = self.grid(input, output, &high, state.positive)?;
                let values = self.simulator.simulate(cell, self.sweep.corner, &points)?;
                if values.len() != points.len() {
                    return Err(Error::Measurement(format!(
                        "{}/{input} -> {output}: expected {} results, got {}",
                        cell.name,
                        points.len(),
                        values.len()
                    )));
                }
                for (i, mut value) in values.into_iter().enumerate() {
                    let cap = value.charge_fc.abs() / self.sweep.corner.voltage;
                    value.slew_ps /= self.thresholds.slew.derate;
                    if !cap.is_finite()
                        || !value.delay_ps.is_finite()
                        || !value.slew_ps.is_finite()
                        || value.slew_ps <= 0.0
                    {
                        return Err(Error::Measurement(format!(
                            "{} {:?}: {value:?}",
                            cell.name, points[i]
                        )));
                    }
                    let max: &mut f64 = caps.entry(input).or_insert(cap);
                    *max = max.max(cap);
                    if let Some(best) = timing.values.get_mut(i) {
                        if value.delay_ps > best.delay_ps {
                            *best = value;
                        }
                    } else {
                        timing.values.push(value);
                    }
                }
            }
            timings.push(timing);
        }
        write::cell(
            text,
            cell,
            group,
            &caps,
            &timings,
            self.sweep.loads_ff.len(),
        );
        Ok(())
    }

    fn grid<'a>(
        &self,
        input: &'a str,
        output: &'a str,
        high: &'a [&'a str],
        positive: bool,
    ) -> Result<Vec<Stimulus<'a>>, Error> {
        let t = self.thresholds;
        let volts = |percent: f64| percent * self.sweep.corner.voltage / 100.0;
        let mut points = Vec::new();
        for &slew in self.sweep.slews_ps {
            for &load_ff in self.sweep.loads_ff {
                for output_edge in [Rise, Fall] {
                    let input_edge = if (output_edge == Rise) == positive {
                        Rise
                    } else {
                        Fall
                    };
                    let (start, end) = t.slew_window(input_edge);
                    let ramp_ps = slew * t.slew.derate * 100.0 / (end - start).abs();
                    if !ramp_ps.is_finite() || ramp_ps <= 0.0 {
                        return Err(Error::Invalid("input ramp duration".into()));
                    }
                    let (from, to) = t.slew_window(output_edge);
                    points.push(Stimulus {
                        input,
                        output,
                        high,
                        input_edge,
                        output_edge,
                        ramp_ps,
                        load_ff,
                        input_v: volts(if input_edge == Rise {
                            t.input_rise
                        } else {
                            t.input_fall
                        }),
                        output_v: volts(if output_edge == Rise {
                            t.output_rise
                        } else {
                            t.output_fall
                        }),
                        slew_from_v: volts(from),
                        slew_to_v: volts(to),
                    });
                }
            }
        }
        Ok(points)
    }
}
