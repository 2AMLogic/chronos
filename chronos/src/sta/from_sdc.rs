//! Conversion at the boundary between the SDC reader and timing analysis.

use std::collections::HashSet;
use std::fmt;

use crate::liberty::Direction;
use crate::netlist::{NetId, Netlist};
use crate::sdc::{self, Constraints, Delay, Exception, MinMax, PortConstraints};

use super::{
    Analysis, Clock, ClockPropagation, InputConstraint, OutputConstraint, TimingConstraints,
};

/// Why an SDC constraint cannot be expressed in the analysis model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SdcConversionError {
    /// The analysis would ignore this exception.
    TimingException { command: &'static str },
    /// A timed port needs a value for both analyses.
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
    /// The analysis counts I/O delay from time zero.
    ShiftedClock { port: String, clock: String },
    /// An output constraint holds one clock for both analyses.
    DifferentOutputClocks {
        port: String,
        min: String,
        max: String,
    },
    /// An input arrival cannot carry launch-clock information into a check.
    IncompatibleClocks {
        port: String,
        launch: String,
        capture: String,
    },
    /// Only an output-delay constraint can carry an external pin load.
    PinLoadWithoutOutputDelay { net: String },
    /// Clock names must be distinct in the analysis clock map.
    DuplicateClock { clock: String },
    /// A clock source must be an input port bit.
    InvalidClockSource { clock: String, port: String },
    /// A source port can launch only one clock.
    SharedClockSource { clock: String, port: String },
}

impl fmt::Display for SdcConversionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimingException { command } => write!(f, "the analysis cannot apply {command}"),
            Self::MissingBound { port, quantity, bound } =>
                write!(f, "{port:?} needs a -{bound} value for {quantity}"),
            Self::DifferentTransitions { port, quantity } =>
                write!(f, "{port:?} has different -min and -max values for {quantity}"),
            Self::MissingClock { port, command } => write!(f, "{command} on {port:?} needs -clock"),
            Self::UnknownClock { port, clock } => write!(f, "delay on {port:?} names undefined clock {clock:?}"),
            Self::ShiftedClock { port, clock } => write!(f, "the rising edge of clock {clock:?} for the delay on {port:?} must be at time zero"),
            Self::DifferentOutputClocks { port, min, max } =>
                write!(f, "output {port:?} uses clock {min:?} for -min and {max:?} for -max"),
            Self::IncompatibleClocks { port, launch, capture } =>
                write!(f, "input {port:?} uses clock {launch:?} with a different period or waveform from capture clock {capture:?}"),
            Self::PinLoadWithoutOutputDelay { net } =>
                write!(f, "set_load -pin_load on {net:?} requires an output delay on that port"),
            Self::DuplicateClock { clock } => write!(f, "clock {clock:?} is defined twice"),
            Self::InvalidClockSource { clock, port } => write!(f, "clock {clock:?} needs an input port as its source, got {port:?}"),
            Self::SharedClockSource { clock, port } => write!(f, "the source {port:?} of clock {clock:?} is already in use"),
        }
    }
}

impl std::error::Error for SdcConversionError {}

/// Uses the SDC reader's netlist to resolve bit names and its normalized ps
/// and fF values directly. A data input starts timing only with a delay and
/// a transition for both edges. A clock source needs the same transitions
/// and starts at zero when neither input-delay bound is set. A wire load
/// alone never creates a timing endpoint.
///
/// # Errors
///
/// Returns a [`SdcConversionError`] for partial bounds, unequal min/max
/// slew on one edge, pin loads outside a timed output, and a `set_max_delay`
/// or `set_min_delay`; the other two timing exceptions are carried over as
/// they were read, for the analysis to apply.
/// I/O delays must reference a clock that rises at zero. Outputs need one
/// clock for both bounds. Since an input arrival carries no launch clock,
/// its period and waveform must match every potential capture clock (physical
/// clocks and clocks referenced by output delays). This check is conservative
/// across independent logic cones.
impl TryFrom<&Constraints<'_>> for TimingConstraints {
    type Error = SdcConversionError;

    fn try_from(sdc: &Constraints<'_>) -> Result<Self, Self::Error> {
        let mut timing = Self::default();
        for exception in &sdc.exceptions {
            match exception {
                Exception::FalsePath(_) | Exception::MulticyclePath(_) => {
                    timing.exceptions.push(exception.clone());
                }
                Exception::MaxDelay(_) => {
                    return Err(SdcConversionError::TimingException {
                        command: "set_max_delay",
                    });
                }
                Exception::MinDelay(_) => {
                    return Err(SdcConversionError::TimingException {
                        command: "set_min_delay",
                    });
                }
            }
        }

        let nets = &sdc.netlist().nets;
        let mut sources = HashSet::new();
        for clock in &sdc.clocks {
            let converted = convert_clock(clock, sdc.netlist(), &mut sources)?;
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

        for (i, bit) in nets.iter().enumerate() {
            let id = NetId(i);
            let loads = sdc.loads(id).unwrap_or_default();
            if let Some(wire) = loads.wire {
                timing.wire_caps.insert(bit.name.clone(), wire);
            }
            match sdc.port(id).map(|p| &p.output_delay) {
                Some(delay) if delay.min.is_some() || delay.max.is_some() => {
                    let output = output(sdc, &bit.name, delay, loads.pin.unwrap_or(0.0))?;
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

        let output_clocks: HashSet<_> = timing.outputs.values().map(|o| o.clock.as_str()).collect();
        let capture_clocks: Vec<_> = sdc
            .clocks
            .iter()
            .filter(|c| !c.sources.is_empty() || output_clocks.contains(c.name.as_str()))
            .collect();
        for (i, bit) in nets.iter().enumerate() {
            let id = NetId(i);
            let Some(port) = sdc.port(id) else { continue };
            if let Some(input) =
                input(sdc, &bit.name, port, sources.contains(&id), &capture_clocks)?
            {
                timing.inputs.insert(bit.name.clone(), input);
            }
        }
        Ok(timing)
    }
}

fn convert_clock(
    clock: &sdc::Clock,
    netlist: &Netlist<'_>,
    sources: &mut HashSet<NetId>,
) -> Result<Clock, SdcConversionError> {
    let mut ports = Vec::new();
    for &id in &clock.sources {
        let bit = netlist.nets.get(id.0);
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
    }
    Ok(Clock {
        period: clock.period,
        waveform: clock.waveform.to_vec(),
        propagation: if clock.propagated {
            ClockPropagation::Propagated
        } else {
            ClockPropagation::Ideal
        },
        sources: ports,
    })
}

fn output(
    sdc: &Constraints<'_>,
    name: &str,
    delay: &MinMax<Delay>,
    pin_load: f64,
) -> Result<OutputConstraint, SdcConversionError> {
    let (min, max) = bounds(delay, name, "set_output_delay")?;
    let early = delay_clock(sdc, min, name, "set_output_delay")?;
    let late = delay_clock(sdc, max, name, "set_output_delay")?;
    if early.name != late.name {
        return Err(SdcConversionError::DifferentOutputClocks {
            port: name.to_owned(),
            min: early.name.clone(),
            max: late.name.clone(),
        });
    }
    Ok(OutputConstraint {
        clock: early.name.clone(),
        delay_min: min.value,
        delay_max: max.value,
        pin_load,
    })
}

fn bounds<'a, T>(
    values: &'a MinMax<T>,
    port: &str,
    quantity: &'static str,
) -> Result<(&'a T, &'a T), SdcConversionError> {
    let missing = |bound| SdcConversionError::MissingBound {
        port: port.to_owned(),
        quantity,
        bound,
    };
    Ok((
        values.min.as_ref().ok_or_else(|| missing(Analysis::Min))?,
        values.max.as_ref().ok_or_else(|| missing(Analysis::Max))?,
    ))
}

fn delay_clock<'a>(
    sdc: &'a Constraints<'_>,
    delay: &Delay,
    port: &str,
    command: &'static str,
) -> Result<&'a sdc::Clock, SdcConversionError> {
    let name = delay
        .clock
        .as_deref()
        .ok_or_else(|| SdcConversionError::MissingClock {
            port: port.to_owned(),
            command,
        })?;
    let clock = sdc
        .clock(name)
        .ok_or_else(|| SdcConversionError::UnknownClock {
            port: port.to_owned(),
            clock: name.to_owned(),
        })?;
    if clock.waveform[0] != 0.0 {
        return Err(SdcConversionError::ShiftedClock {
            port: port.to_owned(),
            clock: name.to_owned(),
        });
    }
    Ok(clock)
}

fn input(
    sdc: &Constraints<'_>,
    name: &str,
    port: &PortConstraints,
    source: bool,
    captures: &[&sdc::Clock],
) -> Result<Option<InputConstraint>, SdcConversionError> {
    let delays = &port.input_delay;
    let no_delay = delays.min.is_none() && delays.max.is_none();
    if !source && no_delay && port.input_transition == Default::default() {
        return Ok(None);
    }
    let (arrival_min, arrival_max, clock) = if source && no_delay {
        (0.0, 0.0, None)
    } else {
        let (min, max) = bounds(delays, name, "set_input_delay")?;
        for delay in [min, max] {
            let launch = delay_clock(sdc, delay, name, "set_input_delay")?;
            if let Some(capture) = captures
                .iter()
                .find(|c| c.period != launch.period || c.waveform != launch.waveform)
            {
                return Err(SdcConversionError::IncompatibleClocks {
                    port: name.to_owned(),
                    launch: launch.name.clone(),
                    capture: capture.name.clone(),
                });
            }
        }
        // The two bounds count from clocks of one period and waveform; the
        // early one names the clock the port is launched by.
        (min.value, max.value, min.clock.clone())
    };
    let slew = |values: &MinMax<f64>, quantity| {
        let (min, max) = bounds(values, name, quantity)?;
        if min != max {
            return Err(SdcConversionError::DifferentTransitions {
                port: name.to_owned(),
                quantity,
            });
        }
        Ok(*min)
    };
    Ok(Some(InputConstraint {
        arrival_min,
        arrival_max,
        transition_rise: slew(&port.input_transition.rise, "set_input_transition -rise")?,
        transition_fall: slew(&port.input_transition.fall, "set_input_transition -fall")?,
        clock,
    }))
}
