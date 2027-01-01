//! Conversion at the boundary between the SDC reader and timing analysis.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use crate::liberty::Direction;
use crate::netlist::{NetId, Terminal};
use crate::sdc::{self, Constraints, IoDelay, MinMax, PortConstraints, RiseFall};

mod generated;

use super::{
    Analysis, Clock, ClockLatency, ClockPropagation, InputConstraint, InputReference, Latency,
    OutputConstraint, TimingConstraints, Uncertainty,
};

/// Why an SDC constraint cannot be expressed in the analysis model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SdcConversionError {
    /// A data input has a transition or driving cell but no delay to time it.
    MissingInputDelay { port: String },
    /// A required input transition bound is missing.
    MissingBound {
        port: String,
        quantity: &'static str,
        bound: Analysis,
    },
    /// An edge has only one transition in the analysis model.
    DifferentTransitions {
        port: String,
        quantity: &'static str,
    },
    /// An I/O delay needs an explicit reference clock.
    MissingClock { port: String, command: &'static str },
    /// A delay refers to a clock absent from the model.
    UnknownClock { port: String, clock: String },
    /// Only an output-delay constraint can carry an external pin load.
    PinLoadWithoutOutputDelay { net: String },
    /// Clock names must be distinct in the analysis clock map.
    DuplicateClock { clock: String },
    /// A clock source must be an input port bit.
    InvalidClockSource { clock: String, port: String },
    /// A source port can launch only one clock.
    SharedClockSource { clock: String, port: String },
    /// A clock uncertainty on a port that sources no clock.
    PortWithoutClock { port: String },
    /// No clock reaches the `-source` of a generated clock, or the clock of
    /// its `-master_clock` does not.
    MissingMaster { clock: String },
    /// Several clocks reach the `-source` of a generated clock that names no
    /// `-master_clock`.
    AmbiguousMaster { clock: String, masters: Vec<String> },
    /// Generated clocks that derive from each other.
    GeneratedClockLoop { clocks: Vec<String> },
    /// The generated waveform could not be derived from the resolved master.
    InvalidGeneratedWaveform { clock: String, reason: &'static str },
    /// The port or pin of a generated clock sources another clock already.
    SharedGeneratedSource { clock: String, pin: String },
    /// A generated clock names a terminal absent from the linked netlist.
    InvalidGeneratedTerminal {
        clock: String,
        role: &'static str,
        terminal: Terminal,
    },
    /// The netlist has no timing graph to find a master clock in.
    ClockGraph { reason: String },
}

impl fmt::Display for SdcConversionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingInputDelay { port } => write!(
                f,
                "input port {port:?} needs set_input_delay or a path delay bound"
            ),
            Self::MissingBound {
                port,
                quantity,
                bound,
            } => write!(f, "{port:?} needs a -{bound} value for {quantity}"),
            Self::DifferentTransitions { port, quantity } => write!(
                f,
                "{port:?} has different -min and -max values for {quantity}"
            ),
            Self::MissingClock { port, command } => write!(f, "{command} on {port:?} needs -clock"),
            Self::UnknownClock { port, clock } => {
                write!(f, "delay on {port:?} names undefined clock {clock:?}")
            }
            Self::PinLoadWithoutOutputDelay { net } => write!(
                f,
                "set_load -pin_load on {net:?} requires an output delay on that port"
            ),
            Self::DuplicateClock { clock } => write!(f, "clock {clock:?} is defined twice"),
            Self::InvalidClockSource { clock, port } => write!(
                f,
                "clock {clock:?} needs an input port as its source, got {port:?}"
            ),
            Self::SharedClockSource { clock, port } => write!(
                f,
                "the source {port:?} of clock {clock:?} is already in use"
            ),
            Self::MissingMaster { clock } => write!(
                f,
                "no master clock reaches the -source of generated clock {clock:?}"
            ),
            Self::AmbiguousMaster { clock, masters } => write!(
                f,
                "generated clock {clock:?} needs -master_clock: {masters:?} reach its -source"
            ),
            Self::GeneratedClockLoop { clocks } => {
                write!(f, "generated clocks {clocks:?} form a loop")
            }
            Self::InvalidGeneratedWaveform { clock, reason } => {
                write!(f, "generated clock {clock:?}: {reason}")
            }
            Self::SharedGeneratedSource { clock, pin } => write!(
                f,
                "the pin {pin:?} of generated clock {clock:?} is already in use"
            ),
            Self::InvalidGeneratedTerminal {
                clock,
                role,
                terminal,
            } => write!(
                f,
                "generated clock {clock:?} has invalid {role} terminal {terminal:?}"
            ),
            Self::ClockGraph { reason } => {
                write!(f, "no timing graph to find a master clock in: {reason}")
            }
            Self::PortWithoutClock { port } => write!(
                f,
                "the clock uncertainty on {port:?} needs a clock defined on the port"
            ),
        }
    }
}

impl std::error::Error for SdcConversionError {}

/// Uses the SDC reader's netlist to resolve bit names and its normalized ps
/// and fF values directly. A clock source needs a transition for both
/// edges and starts at zero when neither input delay is set. A data input
/// with only transitions, or only a driving cell, can start at zero for a
/// matching path delay bound. With neither transitions nor delays, a bounded
/// input starts with zero slew. What `set_driving_cell` states is carried
/// over as it is: the analysis reads the cell's tables at the load of the
/// port's net bit, which the conversion cannot know.
///
/// # Errors
///
/// Returns a [`SdcConversionError`] for a missing input delay or transition,
/// unequal min/max slew on one edge and pin loads outside a timed output.
/// A driving cell on one analysis alone is no error: the other analysis
/// keeps the transition of `set_input_transition`. Timing exceptions
/// are carried over in command order for the analysis to apply, and so is
/// what `set_timing_derate` states, as the factors themselves.
/// Each I/O delay keeps its clock edge and the bounds stated on each data
/// transition. The analysis pairs launch and capture over their common period.
impl TryFrom<&Constraints<'_>> for TimingConstraints {
    type Error = SdcConversionError;

    fn try_from(sdc: &Constraints<'_>) -> Result<Self, Self::Error> {
        let mut timing = Self {
            clock_groups: sdc.clock_groups.clone(),
            interclock_uncertainty: sdc.interclock_uncertainty.clone(),
            exceptions: sdc.exceptions.clone(),
            derate: sdc.derate.clone(),
            disabled: sdc.disabled.clone(),
            case_values: sdc.case_values.clone(),
            clock_gating: sdc.clock_gating.clone(),
            drive_limits: sdc.drive_limits.clone(),
            min_pulse_widths: sdc.min_pulse_widths.clone(),
            ..Self::default()
        };

        let netlist = sdc.netlist();
        let nets = &netlist.nets;
        let mut sources = HashSet::new();
        let mut generated = Vec::new();
        for clock in &sdc.clocks {
            if clock.generated.is_some() {
                generated.push(clock);
                continue;
            }
            let converted = convert_clock(clock, sdc, &mut sources)?;
            if timing
                .clocks
                .insert(clock.name.clone(), converted)
                .is_some()
            {
                return Err(SdcConversionError::DuplicateClock {
                    clock: clock.name.clone(),
                });
            }
        }

        if !generated.is_empty() {
            generated::convert(sdc, &generated, &mut timing.clocks)?;
        }
        let generated_inputs: HashSet<_> = generated
            .into_iter()
            .filter_map(|clock| {
                let Terminal::Port(id) = clock.generated.as_ref()?.target else {
                    return None;
                };
                matches!(nets[id.0].port, Some(Direction::Input | Direction::Inout)).then_some(id)
            })
            .collect();

        for (i, bit) in nets.iter().enumerate() {
            let id = NetId(i);
            let loads = sdc.loads(id).unwrap_or_default();
            if let Some(wire) = loads.wire.filter(|_| netlist.wire_head(id) == Some(id)) {
                timing.wire_caps.insert(bit.name.clone(), wire);
            }
            match sdc.port(id).map(|p| &p.output_delay) {
                Some(delay) if !delay.is_empty() => {
                    let output = OutputConstraint {
                        delays: io_delays(sdc, &bit.name, "set_output_delay", delay)?,
                        pin_load: loads.pin.unwrap_or(0.0),
                    };
                    timing.outputs.insert(bit.name.clone(), output);
                }
                _ if loads.pin.is_some() => {
                    return Err(SdcConversionError::PinLoadWithoutOutputDelay {
                        net: bit.name.clone(),
                    })
                }
                _ => {}
            }
        }

        let has_bounds = timing.has_delay_bounds();
        for (i, bit) in nets.iter().enumerate() {
            let id = NetId(i);
            let Some(port) = sdc.port(id) else { continue };
            let clock_source = sources.contains(&id);
            if port.clock_uncertainty != MinMax::default() && !clock_source {
                return Err(SdcConversionError::PortWithoutClock {
                    port: bit.name.clone(),
                });
            }
            let needs_clock_transition = clock_source || generated_inputs.contains(&id);
            if let Some(input) = input(sdc, &bit.name, port, needs_clock_transition, has_bounds)? {
                timing.inputs.insert(bit.name.clone(), input);
            }
        }
        Ok(timing)
    }
}

fn convert_clock(
    clock: &sdc::Clock,
    sdc: &Constraints<'_>,
    sources: &mut HashSet<NetId>,
) -> Result<Clock, SdcConversionError> {
    let mut ports = Vec::new();
    let mut port_uncertainty = BTreeMap::new();
    for &id in &clock.sources {
        let bit = sdc.netlist().nets.get(id.0);
        let Some(bit) = bit.filter(|b| matches!(b.port, Some(Direction::Input | Direction::Inout)))
        else {
            return Err(SdcConversionError::InvalidClockSource {
                clock: clock.name.clone(),
                port: bit.map_or_else(|| format!("net bit #{}", id.0), |b| b.name.clone()),
            });
        };
        if !sources.insert(id) {
            return Err(SdcConversionError::SharedClockSource {
                clock: clock.name.clone(),
                port: bit.name.clone(),
            });
        }
        ports.push(bit.name.clone());
        if let Some(port) = sdc
            .port(id)
            .filter(|p| p.clock_uncertainty != MinMax::default())
        {
            // Resolve each margin before converting an absent value to zero.
            let margins = MinMax {
                max: port.clock_uncertainty.max.or(clock.uncertainty.max),
                min: port.clock_uncertainty.min.or(clock.uncertainty.min),
            };
            port_uncertainty.insert(bit.name.clone(), uncertainty(margins));
        }
    }
    Ok(Clock {
        generated: None,
        period: clock.period,
        waveform: clock.waveform.to_vec(),
        propagation: if clock.propagated {
            ClockPropagation::Propagated
        } else {
            ClockPropagation::Ideal
        },
        sources: ports,
        latency: ClockLatency {
            source: latency(clock.latency.source),
            network: latency(clock.latency.network),
        },
        transition: latency(clock.transition),
        uncertainty: uncertainty(clock.uncertainty),
        port_uncertainty,
    })
}

/// A latency of the SDC model in the units of the analysis: zero where no
/// command stated one.
fn latency(latency: sdc::Latency) -> Latency {
    let edges = |values: Option<RiseFall<Option<f64>>>| RiseFall {
        rise: values.and_then(|values| values.rise).unwrap_or_default(),
        fall: values.and_then(|values| values.fall).unwrap_or_default(),
    };
    Latency {
        min: edges(latency.0.min),
        max: edges(latency.0.max),
    }
}

/// An uncertainty of the SDC model: its late bound is the setup uncertainty
/// and its early bound the hold uncertainty, zero where none is stated.
fn uncertainty(uncertainty: MinMax<f64>) -> Uncertainty {
    Uncertainty {
        setup: uncertainty.max.unwrap_or_default(),
        hold: uncertainty.min.unwrap_or_default(),
    }
}

fn io_delays(
    sdc: &Constraints<'_>,
    port: &str,
    command: &'static str,
    delays: &[IoDelay<Option<String>>],
) -> Result<Vec<IoDelay>, SdcConversionError> {
    delays
        .iter()
        .map(|delay| {
            let name = delay
                .clock
                .as_ref()
                .ok_or_else(|| SdcConversionError::MissingClock {
                    port: port.to_owned(),
                    command,
                })?;
            if sdc.clock(name).is_none() {
                return Err(SdcConversionError::UnknownClock {
                    port: port.to_owned(),
                    clock: name.clone(),
                });
            }
            Ok(IoDelay {
                clock: name.clone(),
                clock_edge: delay.clock_edge,
                values: delay.values,
            })
        })
        .collect()
}

fn input(
    sdc: &Constraints<'_>,
    name: &str,
    port: &PortConstraints,
    clock_source: bool,
    has_bounds: bool,
) -> Result<Option<InputConstraint>, SdcConversionError> {
    let delays = &port.input_delay;
    let no_delay = delays.is_empty();
    if !clock_source
        && no_delay
        && port.input_transition == Default::default()
        && !port.driving_cell.is_set()
    {
        return Ok(None);
    }
    let reference = if !no_delay {
        InputReference::Clocked(io_delays(sdc, name, "set_input_delay", delays)?)
    } else if clock_source {
        InputReference::Unclocked { min: 0.0, max: 0.0 }
    } else if has_bounds {
        InputReference::PathDelayOnly
    } else {
        return Err(SdcConversionError::MissingInputDelay {
            port: name.to_owned(),
        });
    };
    // The transition of one edge for the analyses no driving cell drives.
    // Under an analysis one drives, the analysis reads the cell's own
    // transition, so a bound `set_input_transition` states there is not
    // needed, and not missed; a bound it does not state there is not missed
    // either.
    let slew = |values: &MinMax<f64>, edge: sdc::Edge, quantity| {
        let driven = |analysis| {
            port.driving_cell
                .get(
                    edge,
                    match analysis {
                        Analysis::Min => sdc::Bound::Min,
                        Analysis::Max => sdc::Bound::Max,
                    },
                )
                .is_some()
        };
        let used = |analysis: Analysis, value: Option<f64>| match (value, driven(analysis)) {
            (Some(value), _) => Ok(Some(value)),
            (None, true) => Ok(None),
            (None, false) => Err(SdcConversionError::MissingBound {
                port: name.to_owned(),
                quantity,
                bound: analysis,
            }),
        };
        let (min, max) = (
            used(Analysis::Min, values.min)?,
            used(Analysis::Max, values.max)?,
        );
        match (min, max) {
            // The bounds agree, or the analysis reads one alone: the other
            // is not read where a driving cell drives its analysis.
            (Some(min), Some(max))
                if min != max && !driven(Analysis::Min) && !driven(Analysis::Max) =>
            {
                Err(SdcConversionError::DifferentTransitions {
                    port: name.to_owned(),
                    quantity,
                })
            }
            (Some(min), Some(max)) => Ok(if driven(Analysis::Min) { max } else { min }),
            (Some(value), _) | (None, Some(value)) => Ok(value),
            (None, None) => Ok(0.0),
        }
    };
    Ok(Some(InputConstraint {
        transition_rise: slew(
            &port.input_transition.rise,
            sdc::Edge::Rise,
            "set_input_transition -rise",
        )?,
        transition_fall: slew(
            &port.input_transition.fall,
            sdc::Edge::Fall,
            "set_input_transition -fall",
        )?,
        driving_cell: port.driving_cell.clone(),
        reference,
    }))
}
