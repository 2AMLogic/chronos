//! Timing guidance for placement and routing: how critical each net is, how
//! much headroom its driver and its loads have to the drive limits of the
//! library, and which cells can stand in for one another.
//!
//! [`guidance`] reads a linked [`Netlist`], its [`TimingConstraints`] and the
//! [`TimingResult`] of the analysis under them, and states, per net bit:
//!
//! * **Criticality.** The least slack over the timed paths through the
//!   driver and the loads of the net ([`TimingResult::slacks`]), under
//!   `Max` for setup and under `Min` for hold; `None` where no timed path
//!   passes the net, so that a net a clock network alone reaches, or one
//!   that ends before any check, states `None` and never zero.
//!   `criticality` is `min(1, max(0, 1 − s / T_ref))^α` of the setup slack
//!   `s`: 1 where the worst path through the net fails, 0 where its slack
//!   is `T_ref` or more, and in between for a slack between them, within
//!   `[0, 1]` for a negative slack too. `α` is
//!   [`criticality_exponent`](GuidanceOptions::criticality_exponent), 1 by
//!   default. `T_ref` is [`reference_slack_ps`](GuidanceOptions::reference_slack_ps)
//!   when the options state it, else the smallest period among the clocks
//!   of the constraints, so that with several clocks a path captured by the
//!   fastest one is critical at the slack its period leaves. With no clock
//!   and no stated reference there is no `T_ref`, and `criticality` is
//!   `None`.
//! * **Load and fanout.** Capacitance is the total the driver sees in fF
//!   ([`TimingResult::loads`]). Fanout sums each load pin's `fanout_load`,
//!   falling back to `default_fanout_load` and then zero. Output ports add
//!   zero fanout load. The separate sink count counts every load terminal.
//! * **Slew.** The driver and each sink have their own transition limit.
//!   The net reports the smallest sink limit, the largest sink slew
//!   ([`TimingResult::slews`]), and the least slack computed at a sink
//!   with both a limit and a measured slew.
//!
//! Each limit is the minimum of the applicable SDC port and design limits
//! and the effective Liberty pin limit. Liberty Reference Manual R-2020.09,
//! table 1, assigns the library defaults to output pins. Each effective
//! limit carries its [source](LimitSource). Slack is limit less value.
//! The summary counts every violated (pin or port, limit) pair and states
//! worst and total negative endpoint slack under each timing analysis.
//! OpenSTA 3.1.0 omits the library default capacitance check.
//!
//!
//! The nets are listed by name. With [`max_nets`](GuidanceOptions::max_nets)
//! the most critical ones come first, by criticality and then by name, and
//! the list is cut to that many; the summary says how many there are.
//! Every name of a wire reports the same guidance over its driver and sinks.
//!
//! [`cell_groups`] clusters the cells of a library that a sizing pass can
//! choose between: the cells whose pins have the same names and directions,
//! with the same supply pins (`pg_pin` and the related supplies of each
//! pin), whose output pins have the same boolean `function`, and whose `ff`
//! and `latch` groups behave alike, each ordered from the weakest to the
//! strongest drive. Sizing variants must have matching modeled timing arcs
//! and table availability on each pin. A cell needs a function for every
//! output. The comparison enumerates up to 20 input and state variables
//! and omits cells whose behaviour cannot be established within those
//! variables, including those with unmodeled pins such as three-state
//! outputs. Only groups of two cells or more are listed. [`buffer_cells`]
//! lists single-input, non-inverting buffers for repeater insertion,
//! including singletons.
//! Both lists exclude cells marked `dont_use`, and cells with an arc that
//! [`crate::sta`] would time from a table over a coordinate it cannot supply,
//! such as `normalized_voltage`. In a library with delay
//! tables they also exclude a cell with an output that has no delay arc,
//! and a list with any measured drive resistance leaves out the cells
//! without one: an unknown drive has no rank.
//!
//! The values are those of the analysis, in ps and fF.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use crate::liberty::{
    Cell, ClearPreset, Direction, Expr, Library, Pin, Table, TimingSense, TimingType, Variable,
};
use crate::netlist::{Netlist, Terminal};
use crate::sdc::DriveLimits;
pub use crate::sdc::Limit;
use crate::sta::{supports_coordinates, Analysis, TimingConstraints, TimingResult};

/// The timing guidance of a design for placement and routing.
///
/// Supply the library used to link `netlist` and the result of analyzing
/// that netlist under `constraints`.
///
/// # Errors
///
/// Returns a [`GuidanceError::CriticalityExponent`] when
/// [`criticality_exponent`](GuidanceOptions::criticality_exponent) is not a
/// positive finite number, and a [`GuidanceError::ReferenceSlack`] when
/// [`reference_slack_ps`](GuidanceOptions::reference_slack_ps) is not a
/// positive finite number. Returns [`GuidanceError::NetLoadMismatch`] if
/// the names of the result's net loads do not match the netlist in order.
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse as parse_library, Library};
/// use chronos::netlist::{link, parse};
/// use chronos::pnr_guidance::{cell_groups, guidance, GuidanceOptions, Limit};
/// use chronos::sta::{
///     analyze, Clock, ClockPropagation, InputConstraint, InputReference, OutputConstraint,
///     TimingConstraints,
/// };
///
/// let library_src = r#"
///   library (demo) {
///     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
///     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
///     default_max_transition : 30.0;
///     lu_table_template (t) {
///       variable_1 : input_net_transition;
///       index_1 ( "5.0, 50.0" );
///     }
///     cell (INV) {
///       pin (A) { direction : input; capacitance : 2.0; }
///       pin (ZN) {
///         direction : output;
///         function : "A'";
///         max_capacitance : 8.0;
///         timing () {
///           related_pin : "A"; timing_sense : negative_unate;
///           cell_rise (t) { values ( "22.0, 40.0" ); }
///           cell_fall (t) { values ( "16.5, 30.0" ); }
///           rise_transition (t) { values ( "31.0, 40.0" ); }
///           fall_transition (t) { values ( "31.0, 40.0" ); }
///         }
///       }
///     }
///   }
/// "#;
/// let library = Library::from_ast(&parse_library(library_src)?)?;
/// let netlist_src = "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
/// let netlist = link(&parse(netlist_src)?.modules[0], &library)?;
/// let constraints = TimingConstraints {
///     clocks: [("vclk".to_owned(), Clock {
///         period: 100.0, waveform: vec![0.0, 50.0],
///         propagation: ClockPropagation::Ideal, sources: Vec::new(), ..Default::default()
///     })].into(),
///     inputs: [("a".to_owned(), InputConstraint {
///         transition_rise: 10.0, transition_fall: 10.0,
///         driving_cell: Default::default(),
///         reference: InputReference::clock("vclk", 10.0, 10.0),
///     })].into(),
///     outputs: [("b".to_owned(), OutputConstraint::new("vclk", 1.0, 5.0, 12.0))].into(),
///     clock_groups: Vec::new(),
///     interclock_uncertainty: Default::default(),
///     wire_caps: Default::default(), exceptions: Vec::new(), disabled: Vec::new(),
///     case_values: Vec::new(),
///     clock_gating: Default::default(),
///     drive_limits: Default::default(),
///     min_pulse_widths: Default::default(),
///     derate: Default::default(),
/// };
/// let timing = analyze(&netlist, &constraints)?;
/// let result = guidance(&netlist, &library, &constraints, &timing, &GuidanceOptions::default())?;
///
/// // A falling edge on a takes 22 + 18 * 5 / 45 = 24 ps to rise on b, and
/// // switches in 31 + 9 * 5 / 45 = 32 ps: b loads u1/ZN with its pin load.
/// let b = &result.nets[1];
/// assert_eq!((b.net_name.as_str(), b.total_load_ff), ("b", 12.0));
/// assert_eq!((b.max_cap_limit_ff, b.cap_slack_ff), (Some(8.0), Some(-4.0)));
/// // b is a port with no SDC limit: its slew is stated, and
/// // no limit or slew slack is.
/// assert_eq!((b.worst_sink_slew_ps, b.max_slew_limit_ps, b.slew_slack_ps), (Some(32.0), None, None));
/// // Required at 95 ps against an arrival at 34 ps: 61 ps of setup slack,
/// // so b is critical at 1 - 61 / 100.
/// assert_eq!(b.worst_setup_slack_ps, Some(61.0));
/// assert!((b.criticality.unwrap() - 0.39).abs() < 1e-12);
/// // The 32 ps at u1/ZN break the library's default of 30 ps.
/// assert_eq!(
///     result.violations.iter().map(|v| (v.pin.as_str(), v.kind, v.slack)).collect::<Vec<_>>(),
///     [
///         ("u1/ZN", Limit::MaxCapacitance, -4.0),
///         ("u1/ZN", Limit::MaxTransition, -2.0)
///     ]
/// );
/// assert_eq!(result.summary.electrical_violation_count, 2);
/// // A library with one cell has no group of cells to choose between.
/// assert!(cell_groups(&library).is_empty());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn guidance(
    netlist: &Netlist<'_>,
    library: &Library,
    constraints: &TimingConstraints,
    result: &TimingResult,
    options: &GuidanceOptions,
) -> Result<Guidance, GuidanceError> {
    if !options.criticality_exponent.is_finite() || options.criticality_exponent <= 0.0 {
        return Err(GuidanceError::CriticalityExponent {
            value: options.criticality_exponent,
        });
    }
    let reference = match options.reference_slack_ps {
        Some(value) if value.is_finite() && value > 0.0 => Some(value),
        Some(value) => return Err(GuidanceError::ReferenceSlack { value }),
        None => constraints
            .clocks
            .values()
            .map(|clock| clock.period)
            .filter(|period| period.is_finite() && *period > 0.0)
            .fold(None, |smallest: Option<f64>, period| {
                Some(smallest.map_or(period, |kept| kept.min(period)))
            }),
    };
    if result
        .loads
        .iter()
        .map(|load| &load.name)
        .ne(netlist.nets.iter().map(|bit| &bit.name))
    {
        return Err(GuidanceError::NetLoadMismatch);
    }
    // Each pin states one slack per analysis.
    let mut slacks: BTreeMap<&str, [Option<f64>; 2]> = BTreeMap::new();
    for slack in &result.slacks {
        let at = slacks.entry(slack.pin.as_str()).or_insert([None; 2]);
        at[match slack.analysis {
            Analysis::Min => 0,
            Analysis::Max => 1,
        }] = Some(slack.slack);
    }
    let slews: BTreeMap<&str, f64> = result
        .slews
        .iter()
        .map(|slew| (slew.pin.as_str(), slew.slew))
        .collect();
    let pin_of = |terminal| match terminal {
        Terminal::Pin { instance, pin } => Some(netlist.instances[instance].pins[pin].pin),
        Terminal::Port(_) => None,
    };
    let bound = |terminal, kind| {
        effective_limit(
            kind,
            terminal,
            pin_of(terminal),
            library,
            &constraints.drive_limits,
        )
    };
    let mut violations = Vec::new();
    let mut nets = Vec::with_capacity(netlist.nets.len());
    for aliases in netlist.wires() {
        let head = aliases[0];
        let (bit, load) = (&netlist.nets[head.0], &result.loads[head.0]);
        let driver_pin = bit.driver.map(|driver| netlist.report_name(driver));
        let [mut hold, mut setup] = driver_pin
            .as_deref()
            .and_then(|name| slacks.get(name))
            .copied()
            .unwrap_or_default();
        let driver_limit = |kind| bit.driver.and_then(|driver| bound(driver, kind));
        let cap = driver_limit(Limit::MaxCapacitance);
        let fanout_limit = driver_limit(Limit::MaxFanout);
        let driver_slew = driver_limit(Limit::MaxTransition);
        let mut fanout_load = -0.0; // The empty f64 sum.
        let mut worst_sink_slew_ps = None;
        let mut sink_limit = None;
        let mut slew_slack_ps = None;
        for (_, sink) in netlist.wire_loads(head) {
            let name = netlist.report_name(sink);
            if let Some(&[sink_hold, sink_setup]) = slacks.get(name.as_str()) {
                hold = min_slack(hold, sink_hold);
                setup = min_slack(setup, sink_setup);
            }
            let slew = slews.get(name.as_str()).copied();
            let limit = bound(sink, Limit::MaxTransition);
            worst_sink_slew_ps = worst_sink_slew_ps.into_iter().chain(slew).reduce(f64::max);
            sink_limit = sink_limit.into_iter().chain(limit).min_by(Bound::compare);
            let margin = limit.zip(slew).map(|(limit, slew)| limit.value - slew);
            slew_slack_ps = min_slack(slew_slack_ps, margin);
            if let Some(weight) =
                pin_of(sink).and_then(|pin| pin.fanout_load.or(library.default_fanout_load))
            {
                fanout_load += weight;
            }
        }
        // Summing fractional loads rounds: 0.1 + 0.2 is not above 0.3.
        let fanout_load = match fanout_limit {
            Some(limit) if at_limit(fanout_load, limit.value) => limit.value,
            _ => fanout_load,
        };
        if let Some(driver) = &driver_pin {
            for (kind, limit, value) in [
                (Limit::MaxCapacitance, cap, load.cap_ff),
                (Limit::MaxFanout, fanout_limit, fanout_load),
            ] {
                if let Some(row) =
                    limit.and_then(|limit| limit.violation(kind, value, || driver.clone()))
                {
                    violations.push(row);
                }
            }
        }
        let criticality = setup
            .zip(reference)
            .map(|(slack, reference)| criticality(slack, reference, options.criticality_exponent));
        nets.extend(aliases.iter().map(|net| NetGuidance {
            net_name: netlist.nets[net.0].name.clone(),
            driver_pin: driver_pin.clone(),
            sink_count: load.fanout,
            total_load_ff: load.cap_ff,
            max_cap_limit_ff: cap.map(|b| b.value),
            cap_limit_source: cap.map(|b| b.source),
            cap_slack_ff: cap.map(|b| b.value - load.cap_ff),
            fanout_load,
            max_fanout_limit: fanout_limit.map(|b| b.value),
            fanout_limit_source: fanout_limit.map(|b| b.source),
            fanout_slack: fanout_limit.map(|b| b.value - fanout_load),
            driver_slew_limit_ps: driver_slew.map(|b| b.value),
            driver_slew_limit_source: driver_slew.map(|b| b.source),
            worst_sink_slew_ps,
            max_slew_limit_ps: sink_limit.map(|b| b.value),
            slew_limit_source: sink_limit.map(|b| b.source),
            slew_slack_ps,
            worst_setup_slack_ps: setup,
            worst_hold_slack_ps: hold,
            criticality,
        }));
    }
    let net_count = nets.len();
    let nets_truncated = options.max_nets.is_some_and(|max| nets.len() > max);
    if nets_truncated {
        nets.sort_by(|a, b| {
            b.criticality
                .partial_cmp(&a.criticality)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.net_name.cmp(&b.net_name))
        });
        nets.truncate(options.max_nets.unwrap_or(0));
    } else {
        nets.sort_by(|a, b| a.net_name.cmp(&b.net_name));
    }
    // Slew is checked on both sides of a wire, including an instance pin
    // whose timing is known even when it has no net connection.
    let pins = netlist
        .instances
        .iter()
        .enumerate()
        .flat_map(|(instance, cell)| {
            (0..cell.pins.len()).map(move |pin| Terminal::Pin { instance, pin })
        });
    let ports = netlist
        .nets
        .iter()
        .enumerate()
        .filter(|(_, bit)| bit.port.is_some())
        .map(|(i, _)| Terminal::Port(crate::netlist::NetId(i)));
    for terminal in pins.chain(ports) {
        let Some(limit) = bound(terminal, Limit::MaxTransition) else {
            continue;
        };
        let name = netlist.report_name(terminal);
        if let Some(&value) = slews.get(name.as_str()) {
            violations.extend(limit.violation(Limit::MaxTransition, value, || name));
        }
    }
    violations.sort_by(|a, b| a.pin.cmp(&b.pin).then(a.kind.cmp(&b.kind)));
    let (cell_groups, buffer_cells) = if options.cell_groups {
        (cell_groups(library), buffer_cells(library))
    } else {
        (Vec::new(), Vec::new())
    };
    let summary = Summary {
        worst_setup_slack_ps: worst_slack(result, Analysis::Max),
        total_negative_setup_slack_ps: total_negative_slack(result, Analysis::Max),
        worst_hold_slack_ps: worst_slack(result, Analysis::Min),
        total_negative_hold_slack_ps: total_negative_slack(result, Analysis::Min),
        electrical_violation_count: violations.len(),
        net_count,
        nets_truncated,
        reference_slack_ps: reference,
    };
    Ok(Guidance {
        summary,
        nets,
        violations,
        cell_groups,
        buffer_cells,
    })
}

fn min_slack(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    a.into_iter().chain(b).reduce(f64::min)
}

/// The criticality of a slack `slack_ps` against the reference
/// `reference_ps`: `min(1, max(0, 1 − slack / reference))^exponent`.
pub fn criticality(slack_ps: f64, reference_ps: f64, exponent: f64) -> f64 {
    (1.0 - slack_ps / reference_ps)
        .clamp(0.0, 1.0)
        .powf(exponent)
}

fn worst_slack(result: &TimingResult, analysis: Analysis) -> Option<f64> {
    result
        .paths
        .iter()
        .filter(|path| path.analysis == analysis)
        .map(|path| path.slack)
        .min_by(f64::total_cmp)
}

fn total_negative_slack(result: &TimingResult, analysis: Analysis) -> Option<f64> {
    worst_slack(result, analysis).map(|_| {
        result
            .paths
            .iter()
            .filter(|path| path.analysis == analysis && path.slack < 0.0)
            .fold(0.0, |total, path| total + path.slack)
    })
}

/// Origin of an effective electrical limit. Order breaks ties between
/// equal values, including equal minimum slew limits at different sinks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(
    feature = "cli",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum LimitSource {
    /// An SDC command on the port.
    SdcPort,
    /// An SDC command on the design.
    SdcDesign,
    /// An explicit Liberty pin attribute.
    LibertyPin,
    /// A Liberty library default for an output, or for the fanout of a
    /// bidirectional driver.
    LibertyDefault,
}

#[derive(Clone, Copy)]
struct Bound {
    value: f64,
    source: LimitSource,
}

impl Bound {
    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        // Adding zero turns -0 into 0, so that the two tie on their source.
        (self.value + 0.0)
            .total_cmp(&(other.value + 0.0))
            .then(self.source.cmp(&other.source))
    }

    fn violation(
        self,
        kind: Limit,
        value: f64,
        name: impl FnOnce() -> String,
    ) -> Option<LimitViolation> {
        (value > self.value).then(|| LimitViolation {
            pin: name(),
            kind,
            limit: self.value,
            source: self.source,
            value,
            slack: self.value - value,
        })
    }
}

/// Whether `sum` differs from `limit` by no more than summation roundoff.
fn at_limit(sum: f64, limit: f64) -> bool {
    (sum - limit).abs() <= 1e-9 * limit.abs().max(1.0)
}

fn effective_limit(
    kind: Limit,
    terminal: Terminal,
    pin: Option<&Pin>,
    library: &Library,
    sdc: &DriveLimits,
) -> Option<Bound> {
    let liberty = pin.and_then(|pin| {
        let (explicit, effective) = match kind {
            Limit::MaxCapacitance => (pin.max_capacitance, library.max_capacitance(pin)),
            Limit::MaxTransition => (pin.max_transition, library.max_transition(pin)),
            // Only a driver is asked for this limit, so a bidirectional
            // pin here drives its net and takes the output default.
            Limit::MaxFanout => (
                pin.max_fanout,
                library.max_fanout(pin).or(library
                    .default_max_fanout
                    .filter(|_| pin.direction == Direction::Inout)),
            ),
        };
        effective.map(|value| Bound {
            value,
            source: if explicit.is_some() {
                LimitSource::LibertyPin
            } else {
                LimitSource::LibertyDefault
            },
        })
    });
    let port = match terminal {
        Terminal::Port(id) => sdc.ports.get(&id).and_then(|limits| limits.get(&kind)),
        Terminal::Pin { .. } => None,
    };
    [
        port.map(|&value| Bound {
            value,
            source: LimitSource::SdcPort,
        }),
        sdc.design.get(&kind).map(|&value| Bound {
            value,
            source: LimitSource::SdcDesign,
        }),
        liberty,
    ]
    .into_iter()
    .flatten()
    .min_by(Bound::compare)
}

/// The cells of `library` that can stand in for one another, as the
/// [module documentation](self) describes, in the order of the library.
pub fn cell_groups(library: &Library) -> Vec<CellGroup> {
    let mut groups: Vec<(Behaviour<'_>, Vec<&Cell>)> = Vec::new();
    for cell in characterized_cells(library) {
        let Some(key) = Behaviour::of_candidate(cell) else {
            continue;
        };
        match groups.iter_mut().find(|(kept, _)| *kept == key) {
            Some((_, cells)) => cells.push(cell),
            None => groups.push((key, vec![cell])),
        }
    }
    groups
        .into_iter()
        .map(|(_, cells)| CellGroup {
            cells: by_drive(cells),
        })
        .filter(|group| group.cells.len() > 1)
        .collect()
}

/// Single-input, single-output non-inverting buffers for repeater insertion,
/// from weakest to strongest drive. A buffer with more than one power or
/// ground supply, such as a level shifter, is left out: inserting it would
/// ask for a connection the design may not have.
pub fn buffer_cells(library: &Library) -> Vec<CellDrive> {
    by_drive(characterized_cells(library).filter(|cell| {
        cell.pins.len() == 2
            && single_supply(cell)
            && cell.ff.is_none()
            && cell.latches.is_empty()
            && Behaviour::of_candidate(cell).is_some_and(|behaviour| {
                behaviour
                    .pins
                    .iter()
                    .any(|(_, direction)| *direction == Direction::Input)
                    && behaviour
                        .pins
                        .iter()
                        .any(|(_, direction)| *direction == Direction::Output)
                    && matches!(
                        behaviour.outputs.as_slice(),
                        [output] if output.as_slice() == [false, true]
                    )
            })
    }))
}

/// In a library with delay tables, candidates need a delay arc on every output.
/// A library without delay tables still supplies unranked functional matches.
/// A cell with a table that [`crate::sta`] cannot read is never a candidate.
fn characterized_cells(library: &Library) -> impl Iterator<Item = &Cell> {
    let delays = |pin: &Pin| {
        pin.timing
            .iter()
            .any(|arc| arc.cell_rise.is_some() || arc.cell_fall.is_some())
    };
    let timed_library = library.cells.iter().flat_map(|cell| &cell.pins).any(delays);
    let readable = |cell: &Cell| {
        cell.pins
            .iter()
            .flat_map(|pin| &pin.timing)
            .all(supports_coordinates)
    };
    library.cells.iter().filter(move |cell| {
        readable(cell)
            && (!timed_library
                || cell
                    .pins
                    .iter()
                    .filter(|pin| pin.direction == Direction::Output)
                    .all(delays))
    })
}

/// Which paths and checks a candidate can time. Compare presence of delay,
/// transition and constraint tables; values can differ with drive strength.
#[derive(Debug, PartialEq, Eq, Hash)]
struct ArcCoverage<'a> {
    pin: &'a str,
    related_pin: Option<&'a str>,
    kind: TimingType,
    sense: TimingSense,
    rise: [bool; 3],
    fall: [bool; 3],
}

fn timing_coverage(cell: &Cell) -> HashSet<ArcCoverage<'_>> {
    cell.pins
        .iter()
        .flat_map(|pin| {
            pin.timing.iter().map(|arc| ArcCoverage {
                pin: &pin.name,
                related_pin: arc.related_pin.as_deref(),
                kind: arc.timing_type.unwrap_or(TimingType::Combinational),
                sense: arc.timing_sense.unwrap_or(TimingSense::NonUnate),
                rise: [
                    arc.cell_rise.is_some(),
                    arc.rise_transition.is_some(),
                    arc.rise_constraint.is_some(),
                ],
                fall: [
                    arc.cell_fall.is_some(),
                    arc.fall_transition.is_some(),
                    arc.fall_constraint.is_some(),
                ],
            })
        })
        .collect()
}

/// Whether a cell states at most one primary power and one primary ground,
/// and no other supply than the bias of its wells.
fn single_supply(cell: &Cell) -> bool {
    let (mut power, mut ground) = (0, 0);
    for pg in &cell.pg_pins {
        match pg.pg_type.as_deref() {
            Some("primary_power") => power += 1,
            Some("primary_ground") => ground += 1,
            Some("nwell" | "pwell" | "deepnwell" | "deeppwell") => {}
            _ => return false,
        }
    }
    power <= 1 && ground <= 1
}

/// Sorts cells by drive resistance, largest first, and then by name.
fn by_drive<'a>(cells: impl IntoIterator<Item = &'a Cell>) -> Vec<CellDrive> {
    let mut cells: Vec<(Option<f64>, &Cell)> =
        cells.into_iter().map(|cell| (drive(cell), cell)).collect();
    // An unknown drive has no rank: it is listed only where no candidate
    // has a measured one, and the order is then by name alone.
    if cells.iter().any(|(drive, _)| drive.is_some()) {
        cells.retain(|(drive, _)| drive.is_some());
    }
    cells.sort_by(|(a, cell), (b, other)| {
        b.partial_cmp(a)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| cell.name.cmp(&other.name))
    });
    cells
        .into_iter()
        .map(|(drive, cell)| CellDrive {
            name: cell.name.clone(),
            drive_ps_per_ff: drive,
            footprint: cell.cell_footprint.clone(),
        })
        .collect()
}

/// The drive resistance of `cell` in ps/fF: the smallest, over its outputs
/// and their delay tables, of how much the delay grows per fF of load
/// between the ends of the load axis, at the smallest input transition.
fn drive(cell: &Cell) -> Option<f64> {
    let mut least: Option<f64> = None;
    for pin in cell
        .pins
        .iter()
        .filter(|pin| matches!(pin.direction, Direction::Output | Direction::Inout))
    {
        for arc in &pin.timing {
            for table in [&arc.cell_rise, &arc.cell_fall].into_iter().flatten() {
                if let Some(slope) = load_slope(table) {
                    least = Some(least.map_or(slope, |kept| kept.min(slope)));
                }
            }
        }
    }
    least
}

/// How much a delay table grows per fF of load between the ends of its
/// load axis, at the smallest input transition; `None` for a table not
/// indexed by the load.
fn load_slope(table: &Table) -> Option<f64> {
    let along = |axis: &[f64], values: &[f64]| {
        let (&first, rest) = axis.split_first()?;
        let &last = rest.last()?;
        let (&low, values) = values.split_first()?;
        let &high = values.last()?;
        if last > first {
            Some((high - low) / (last - first))
        } else {
            None
        }
    };
    match table {
        Table::Scalar(_) => None,
        Table::One { variable_1, table } => match variable_1 {
            Variable::TotalOutputNetCapacitance => along(table.axis(), table.values()),
            _ => None,
        },
        Table::Two {
            variable_1,
            variable_2,
            table,
        } => {
            let width = table.axis2().len();
            match (*variable_1, *variable_2) {
                (Variable::TotalOutputNetCapacitance, _) => {
                    let first_column: Vec<f64> = table.values()[..]
                        .chunks_exact(width)
                        .map(|row| row[0])
                        .collect();
                    along(table.axis1(), &first_column)
                }
                (_, Variable::TotalOutputNetCapacitance) => {
                    along(table.axis2(), &table.values()[..width])
                }
                _ => None,
            }
        }
    }
}

/// What a cell does that another must do too to stand in for it: its pins,
/// its timing coverage, and the functions of its outputs and its sequential
/// behaviour as truth tables over the input pins and sequential state variables.
#[derive(Debug, PartialEq, Eq)]
struct Behaviour<'a> {
    pins: Vec<(String, Direction)>,
    /// The supply pins by name, and the supplies of each signal pin in the
    /// order of `pins`: a swap must not ask for another connection.
    supplies: Vec<[Option<String>; 3]>,
    related_supplies: Vec<[Option<String>; 2]>,
    /// One truth table per output pin, in pin name order.
    outputs: Vec<Vec<bool>>,
    sequential: Vec<Seq>,
    timing: HashSet<ArcCoverage<'a>>,
}

/// The `ff` or `latch` groups of a cell as truth tables, with their
/// asynchronous inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seq {
    flip_flop: bool,
    clocked_on: Option<Vec<bool>>,
    secondary_control: Option<Vec<bool>>,
    next_state: Option<Vec<bool>>,
    enable: Option<Vec<bool>>,
    data_in: Option<Vec<bool>>,
    clear: Option<Vec<bool>>,
    preset: Option<Vec<bool>>,
    clear_preset_var1: Option<ClearPreset>,
    clear_preset_var2: Option<ClearPreset>,
}

/// The most input pins and state variables a truth table enumerates.
const MAX_VARIABLES: usize = 20;

impl<'a> Behaviour<'a> {
    fn of_candidate(cell: &'a Cell) -> Option<Self> {
        if cell.dont_use || cell.has_unmodeled_pins {
            return None;
        }
        let mut pins: Vec<_> = cell.pins.iter().collect();
        pins.sort_unstable_by_key(|pin| &pin.name);

        // Give equivalent cells the same truth-table axes even if pin
        // declaration order or the spelling of private state names differs.
        let inputs = pins
            .iter()
            .filter(|pin| matches!(pin.direction, Direction::Input | Direction::Inout))
            .map(|pin| pin.name.as_str());
        let states = cell
            .ff
            .iter()
            .flat_map(|ff| [ff.variable1.as_str(), ff.variable2.as_str()])
            .chain(
                cell.latches
                    .iter()
                    .flat_map(|latch| [latch.variable1.as_str(), latch.variable2.as_str()]),
            );
        let mut bits = BTreeMap::new();
        for name in inputs.chain(states) {
            let bit = bits.len();
            if bit == MAX_VARIABLES || bits.insert(name, bit).is_some() {
                return None;
            }
        }

        let table = |expr: &Expr| {
            // Expr::eval defaults an unassigned variable to false. A sizing
            // group needs a complete assignment for every expression.
            if !expr.all_variables(&|name| bits.contains_key(name)) {
                return None;
            }
            Some(
                (0..1_usize << bits.len())
                    .map(|assignment| {
                        expr.eval(&|name| bits.get(name).map(|bit| assignment & (1 << bit) != 0))
                    })
                    .collect(),
            )
        };
        let optional_table = |expr: Option<&Expr>| match expr {
            Some(expr) => table(expr).map(Some),
            None => Some(None),
        };

        let mut outputs = Vec::new();
        for pin in &pins {
            if matches!(pin.direction, Direction::Output | Direction::Inout) {
                outputs.push(table(pin.function.as_ref()?)?);
            }
        }
        if outputs.is_empty() {
            return None;
        }
        let mut sequential = Vec::new();
        if let Some(ff) = &cell.ff {
            sequential.push(Seq {
                flip_flop: true,
                clocked_on: Some(table(&ff.clocked_on)?),
                secondary_control: optional_table(ff.clocked_on_also.as_ref())?,
                next_state: Some(table(&ff.next_state)?),
                enable: None,
                data_in: None,
                clear: optional_table(ff.clear.as_ref())?,
                preset: optional_table(ff.preset.as_ref())?,
                clear_preset_var1: ff.clear_preset_var1,
                clear_preset_var2: ff.clear_preset_var2,
            });
        }
        for latch in &cell.latches {
            sequential.push(Seq {
                flip_flop: false,
                clocked_on: None,
                secondary_control: optional_table(latch.enable_also.as_ref())?,
                next_state: None,
                enable: optional_table(latch.enable.as_ref())?,
                data_in: optional_table(latch.data_in.as_ref())?,
                clear: optional_table(latch.clear.as_ref())?,
                preset: optional_table(latch.preset.as_ref())?,
                clear_preset_var1: latch.clear_preset_var1,
                clear_preset_var2: latch.clear_preset_var2,
            });
        }
        let mut supplies: Vec<_> = cell
            .pg_pins
            .iter()
            .map(|pg| {
                [
                    Some(pg.name.clone()),
                    pg.pg_type.clone(),
                    pg.voltage_name.clone(),
                ]
            })
            .collect();
        supplies.sort_unstable();
        Some(Self {
            pins: pins
                .iter()
                .map(|pin| (pin.name.clone(), pin.direction))
                .collect(),
            supplies,
            related_supplies: pins
                .iter()
                .map(|pin| {
                    [
                        pin.related_power_pin.clone(),
                        pin.related_ground_pin.clone(),
                    ]
                })
                .collect(),
            outputs,
            sequential,
            timing: timing_coverage(cell),
        })
    }
}

/// What [`guidance`] states beyond the analysis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuidanceOptions {
    /// `α`, the exponent of the criticality: 1 by default, for a criticality
    /// linear in the slack between `T_ref` and zero.
    pub criticality_exponent: f64,
    /// `T_ref` in ps, the setup slack at which a net is not critical: the
    /// smallest clock period when `None`, and no criticality at all when the
    /// constraints state no clock either.
    pub reference_slack_ps: Option<f64>,
    /// The most nets to list, the most critical ones first; `None` lists
    /// them all by name.
    pub max_nets: Option<usize>,
    /// Whether to state the [`cell_groups`] and [`buffer_cells`] of the library.
    pub cell_groups: bool,
}

impl Default for GuidanceOptions {
    fn default() -> Self {
        Self {
            criticality_exponent: 1.0,
            reference_slack_ps: None,
            max_nets: None,
            cell_groups: false,
        }
    }
}

/// The timing guidance of a design.
#[derive(Debug, Clone, PartialEq)]
pub struct Guidance {
    /// The design as a whole.
    pub summary: Summary,
    /// Each net bit of the design, by name, or the most critical ones.
    pub nets: Vec<NetGuidance>,
    /// Each pin that breaks a drive limit, by pin and limit.
    pub violations: Vec<LimitViolation>,
    /// The [`cell_groups`] of the library, when asked for.
    pub cell_groups: Vec<CellGroup>,
    /// The [`buffer_cells`] of the library, when asked for.
    pub buffer_cells: Vec<CellDrive>,
}

/// The timing guidance for a design as a whole.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    /// The least setup slack over the endpoints in ps, or `None` where no
    /// endpoint has a setup path.
    pub worst_setup_slack_ps: Option<f64>,
    /// The sum of the negative setup slacks over the endpoints in ps, zero
    /// where none is negative, or `None` where no endpoint has a setup path.
    pub total_negative_setup_slack_ps: Option<f64>,
    /// The least hold slack over the endpoints in ps, or `None` where no
    /// endpoint has a hold path.
    pub worst_hold_slack_ps: Option<f64>,
    /// The sum of the negative hold slacks over the endpoints in ps, zero
    /// where none is negative, or `None` where no endpoint has a hold path.
    pub total_negative_hold_slack_ps: Option<f64>,
    /// How many (terminal, limit) pairs violate a rule: the length of
    /// [`Guidance::violations`].
    pub electrical_violation_count: usize,
    /// How many net bits the design has, those left out of
    /// [`Guidance::nets`] included.
    pub net_count: usize,
    /// Whether [`Guidance::nets`] leaves net bits out.
    pub nets_truncated: bool,
    /// `T_ref` in ps, the reference of the criticality, or `None` where
    /// there is none.
    pub reference_slack_ps: Option<f64>,
}

/// The timing guidance for one net bit.
#[derive(Debug, Clone, PartialEq)]
pub struct NetGuidance {
    /// The Verilog spelling of the net bit.
    pub net_name: String,
    /// The port or `instance/pin` that drives it, as a timing report writes
    /// it; `None` for an undriven net.
    pub driver_pin: Option<String>,
    /// How many load terminals it has.
    pub sink_count: u32,
    /// The capacitance its driver sees in fF.
    pub total_load_ff: f64,
    /// Effective capacitance limit of its driver in fF.
    pub max_cap_limit_ff: Option<f64>,
    /// The limit less the load in fF; negative when the load breaks it.
    pub cap_slack_ff: Option<f64>,
    /// Source of the effective capacitance limit.
    pub cap_limit_source: Option<LimitSource>,
    /// Sum of Liberty fanout loads at the instance pins on the wire.
    pub fanout_load: f64,
    /// Effective driver fanout limit, in fanout loads.
    pub max_fanout_limit: Option<f64>,
    /// Source of the effective fanout limit.
    pub fanout_limit_source: Option<LimitSource>,
    /// Driver fanout limit less the sum of fanout loads.
    pub fanout_slack: Option<f64>,
    /// Effective transition limit on the driver in ps.
    pub driver_slew_limit_ps: Option<f64>,
    /// Source of the driver's transition limit.
    pub driver_slew_limit_source: Option<LimitSource>,
    /// Source of the smallest transition limit among sinks.
    pub slew_limit_source: Option<LimitSource>,
    /// The largest slew at its loads in ps, over both edges and analyses;
    /// `None` where timing reaches no load.
    pub worst_sink_slew_ps: Option<f64>,
    /// The smallest `max_transition` among its loads in ps; `None` where
    /// no load states one.
    pub max_slew_limit_ps: Option<f64>,
    /// The least over its loads of the limit less the slew, in ps; negative
    /// where a load breaks it.
    pub slew_slack_ps: Option<f64>,
    /// The least setup (`Max`) slack over the timed paths through the net in
    /// ps; `None` where none passes it.
    pub worst_setup_slack_ps: Option<f64>,
    /// The least hold (`Min`) slack over the timed paths through the net in
    /// ps; `None` where none passes it.
    pub worst_hold_slack_ps: Option<f64>,
    /// The criticality of the net, within `[0, 1]`; `None` where no timed
    /// path passes it or there is no reference to scale the slack by.
    pub criticality: Option<f64>,
}

/// A pin that breaks a drive limit.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitViolation {
    /// Port name or `instance/pin`.
    pub pin: String,
    /// The limit it breaks.
    pub kind: Limit,
    /// Source of the effective limit.
    pub source: LimitSource,
    /// The limit in fF, ps or fanout loads.
    pub limit: f64,
    /// The measured value in the same units as the limit.
    pub value: f64,
    /// The limit less the value; negative.
    pub slack: f64,
}

/// Cells that can stand in for one another, from the weakest to the
/// strongest drive.
#[derive(Debug, Clone, PartialEq)]
pub struct CellGroup {
    /// The cells of the group.
    pub cells: Vec<CellDrive>,
}

/// The name, drive and footprint of a sizing or buffer cell.
#[derive(Debug, Clone, PartialEq)]
pub struct CellDrive {
    /// The name of the cell.
    pub name: String,
    /// Its drive resistance in ps/fF, the kΩ its output shows: how much its
    /// delay grows per fF of load, the smallest over its outputs; `None`
    /// where no delay table of the cell is indexed by the load.
    pub drive_ps_per_ff: Option<f64>,
    /// The `cell_footprint` attribute of the cell.
    pub footprint: Option<String>,
}

/// Why timing guidance could not be produced.
#[derive(Debug, Clone, PartialEq)]
pub enum GuidanceError {
    /// The timing result's net loads do not name the netlist's bits in order.
    NetLoadMismatch,
    /// `criticality_exponent` is not a positive finite number.
    CriticalityExponent {
        /// The value.
        value: f64,
    },
    /// `reference_slack_ps` is not a positive finite number.
    ReferenceSlack {
        /// The value.
        value: f64,
    },
}

impl fmt::Display for GuidanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NetLoadMismatch => {
                f.write_str("expected one timing load per net bit in netlist order")
            }
            Self::CriticalityExponent { value } => {
                write!(
                    f,
                    "criticality_exponent {value} is not a positive finite number"
                )
            }
            Self::ReferenceSlack { value } => {
                write!(
                    f,
                    "reference_slack_ps {value} is not a positive finite number"
                )
            }
        }
    }
}

impl std::error::Error for GuidanceError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(source: &str) -> Library {
        Library::from_ast(&crate::liberty::parse(source).unwrap()).unwrap()
    }

    const UNITS: &str = "time_unit : \"1ps\"; capacitive_load_unit (1, ff); voltage_unit : \"1V\";
      current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";";

    #[test]
    fn cells_that_behieve_alike_share_a_group_and_the_rest_stand_alone() {
        // Two inverters written alike, one with its output under another
        // name, a latch and two flip-flops clocked on different edges.
        let library = library(&format!(
            "library (t) {{ {UNITS}
              cell (inv_a) {{ pin (A) {{ direction : input; }}
                pin (ZN) {{ direction : output; function : \"A'\"; }} }}
              cell (inv_b) {{ pin (A) {{ direction : input; }}
                pin (ZN) {{ direction : output; function : \"!A\"; }} }}
              cell (inv_odd) {{ pin (A) {{ direction : input; }}
                pin (ZNQ) {{ direction : output; function : \"A'\"; }} }}
              cell (buf) {{ pin (A) {{ direction : input; }}
                pin (ZN) {{ direction : output; function : \"(A + 0)\"; }} }}
              cell (lat) {{ latch (IQ, IQN) {{}} pin (D) {{ direction : input; }}
                pin (G) {{ direction : input; }} pin (Q) {{ direction : output; function : \"IQ\"; }} }}
              cell (fdr) {{ ff (IQ, IQN) {{ clocked_on : \"C\"; next_state : \"D\"; }}
                pin (D) {{ direction : input; }} pin (C) {{ direction : input; }}
                pin (Q) {{ direction : output; function : \"IQ\"; }} }}
              cell (fds) {{ ff (IQ, IQN) {{ clocked_on : \"C'\"; next_state : \"D\"; }}
                pin (D) {{ direction : input; }} pin (C) {{ direction : input; }}
                pin (Q) {{ direction : output; function : \"IQ\"; }} }}
            }}"
        ));
        let groups = cell_groups(&library);
        let names: Vec<Vec<&str>> = groups
            .iter()
            .map(|group| group.cells.iter().map(|cell| cell.name.as_str()).collect())
            .collect();
        // No delay table states a drive: the cells keep the order of the
        // library, by name.
        assert_eq!(names, [["inv_a", "inv_b"]]);
        assert!(groups[0]
            .cells
            .iter()
            .all(|cell| cell.drive_ps_per_ff.is_none()));
        let buffers = buffer_cells(&library);
        assert_eq!(buffers.len(), 1);
        assert_eq!(buffers[0].name, "buf");
    }

    #[test]
    fn an_unknown_drive_is_not_ranked_with_measured_ones() {
        let buffer = |name: &str, timing: &str| {
            format!(
                "cell ({name}) {{ pin (A) {{ direction : input; }} pin (Z) {{ direction : output;
                   function : \"A\"; {timing} }} }}"
            )
        };
        let measured =
            "timing () { related_pin : \"A\"; cell_rise (d) { values ( \"10, 48\" ); } }";
        let scalar = "timing () { related_pin : \"A\"; cell_rise (s) { values ( \"10, 20\" ); } }";
        let library = library(&format!(
            "library (t) {{ {UNITS}
              lu_table_template (d) {{ variable_1 : total_output_net_capacitance;
                index_1 ( \"1, 20\" ); }}
              lu_table_template (s) {{ variable_1 : input_net_transition; index_1 ( \"5, 50\" ); }}
              {} {} {} {} }}",
            buffer("weak", measured),
            buffer("strong", measured),
            buffer("no_arc", ""),
            buffer("no_slope", scalar),
        ));
        let names = |cells: &[CellDrive]| -> Vec<String> {
            cells.iter().map(|cell| cell.name.clone()).collect()
        };
        let groups = cell_groups(&library);
        assert_eq!(groups.len(), 1);
        assert_eq!(names(&groups[0].cells), ["strong", "weak"]);
        assert_eq!(names(&buffer_cells(&library)), ["strong", "weak"]);
    }

    #[test]
    fn candidates_are_the_cells_the_analysis_can_time() -> Result<(), Box<dyn std::error::Error>> {
        use crate::netlist::{link, parse};
        use crate::sta::{analyze, StaError};

        let buffer = |name: &str, delay: &str, transition: &str| {
            format!(
                "cell ({name}) {{ pin (A) {{ direction : input; capacitance : 1; }}
                   pin (Z) {{ direction : output; function : \"A\";
                     timing () {{ related_pin : \"A\"; timing_sense : positive_unate;
                       cell_rise ({delay}) {{ values ( \"10, 20\", \"30, 80\" ); }}
                       cell_fall ({delay}) {{ values ( \"10, 20\", \"30, 80\" ); }}
                       rise_transition ({transition}) {{ values ( \"10, 20\", \"30, 80\" ); }}
                       fall_transition ({transition}) {{ values ( \"10, 20\", \"30, 80\" ); }}
                     }} }} }}"
            )
        };
        let library = library(&format!(
            "library (t) {{ {UNITS}
              lu_table_template (d) {{ variable_1 : input_net_transition;
                variable_2 : total_output_net_capacitance;
                index_1 ( \"5, 50\" ); index_2 ( \"1, 3\" ); }}
              lu_table_template (v) {{ variable_1 : normalized_voltage;
                variable_2 : total_output_net_capacitance;
                index_1 ( \"0, 1\" ); index_2 ( \"1, 11\" ); }}
              {} {} {} {} }}",
            buffer("BUF", "d", "d"),
            buffer("BUF_X", "d", "d"),
            buffer("BUF_V", "v", "d"),
            buffer("BUF_T", "d", "v"),
        ));
        let timing = |cell: &str| {
            let source =
                format!("module top (a, b); input a; output b; {cell} u (.A(a), .Z(b)); endmodule");
            let modules = parse(&source).unwrap().modules;
            let netlist = link(&modules[0], &library).unwrap();
            let constraints = TimingConstraints::default();
            analyze(&netlist, &constraints).map(|result| {
                let options = GuidanceOptions {
                    cell_groups: true,
                    ..GuidanceOptions::default()
                };
                guidance(&netlist, &library, &constraints, &result, &options).unwrap()
            })
        };
        let guidance = timing("BUF")?;
        let names = |cells: &[CellDrive]| -> Vec<String> {
            cells.iter().map(|cell| cell.name.clone()).collect()
        };
        assert_eq!(guidance.cell_groups.len(), 1);
        assert_eq!(names(&guidance.cell_groups[0].cells), ["BUF", "BUF_X"]);
        assert_eq!(names(&guidance.buffer_cells), ["BUF", "BUF_X"]);
        // The two left out are those the analysis refuses.
        for cell in ["BUF_V", "BUF_T"] {
            assert!(
                matches!(timing(cell), Err(StaError::DelayVariable { .. })),
                "{cell}"
            );
        }
        Ok(())
    }

    #[test]
    fn sizing_variants_preserve_timing_arcs_from_each_input() {
        let nand = |name: &str, arcs: &str| {
            format!(
                "cell ({name}) {{ pin (A) {{ direction : input; }}
                   pin (B) {{ direction : input; }}
                   pin (ZN) {{ direction : output; function : \"!(A * B)\"; {arcs} }} }}"
            )
        };
        let arc = |pin: &str, fall: &str| {
            format!(
                "timing () {{ related_pin : \"{pin}\"; timing_sense : negative_unate;
                   cell_rise (d) {{ values ( \"10, 48\" ); }} {fall} }}"
            )
        };
        let fall = "cell_fall (d) { values ( \"8, 27\" ); }";
        let a = arc("A", fall);
        let b = arc("B", fall);
        let rise_only = arc("B", "");
        let library = library(&format!(
            "library (t) {{ {UNITS}
              lu_table_template (d) {{ variable_1 : total_output_net_capacitance;
                index_1 ( \"1, 20\" ); }}
              {} {} {} {} }}",
            nand("complete", &format!("{a} {b}")),
            nand(
                "other_drive",
                &format!("{b} {a}").replace("8, 27", "8, 17.5")
            ),
            nand("missing_input", &a),
            nand("missing_fall", &format!("{a} {rise_only}")),
        ));
        let groups = cell_groups(&library);
        assert_eq!(groups.len(), 1);
        let names: Vec<_> = groups[0].cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["complete", "other_drive"]);
    }

    #[test]
    fn the_drive_is_the_smaller_load_coefficient_of_an_output() {
        let library = library(&format!(
            "library (t) {{ {UNITS}
              lu_table_template (d) {{ variable_1 : input_net_transition;
                variable_2 : total_output_net_capacitance; index_1 ( \"5, 50\" ); index_2 ( \"1, 20\" ); }}
              cell (weak) {{ pin (A) {{ direction : input; }} pin (Z) {{ direction : output;
                function : \"A\";
                timing () {{ related_pin : \"A\"; cell_rise (d) {{ values ( \"10, 48\", \"40, 78\" ); }}
                  cell_fall (d) {{ values ( \"10, 30\", \"40, 60\" ); }} }} }} }}
              cell (strong) {{ pin (A) {{ direction : input; }} pin (Z) {{ direction : output;
                function : \"A\";
                timing () {{ related_pin : \"A\"; cell_rise (d) {{ values ( \"10, 11.9\", \"40, 41.9\" ); }}
                  cell_fall (d) {{ values ( \"10, 10.95\", \"40, 40.95\" ); }} }} }} }}
            }}"
        ));
        let groups = cell_groups(&library);
        assert_eq!(groups.len(), 1);
        let drives: Vec<f64> = groups[0]
            .cells
            .iter()
            .map(|cell| cell.drive_ps_per_ff.unwrap())
            .collect();
        // (30 - 10) / 19 and (10.95 - 10) / 19: the weakest comes first.
        assert_eq!(drives[0], 20.0 / 19.0);
        assert!((drives[1] - 0.95 / 19.0).abs() < 1e-12);
    }

    #[test]
    fn every_output_needs_a_function_to_prove_cells_equivalent() {
        let pins = r#"pin (A) { direction : input; }
            pin (Y) { direction : output; function : "A"; }
            pin (Z) { direction : output; }"#;
        let library = library(&format!(
            "library (t) {{ {UNITS} cell (one) {{ {pins} }} cell (two) {{ {pins} }} }}"
        ));
        assert!(cell_groups(&library).is_empty());
    }

    #[test]
    fn cells_with_unmodeled_three_state_enables_do_not_join_sizing_groups() {
        let cell = |name: &str, enable: &str| {
            format!(
                r#"cell ({name}) {{
                pin (A) {{ direction : input; }}
                pin (EN) {{ direction : input; }}
                pin (Y) {{ direction : output; function : "A"; {enable} }}
            }}"#
            )
        };
        let cells = [
            cell("high_z_low", r#"three_state : "!EN";"#),
            cell("high_z_high", r#"three_state : "EN";"#),
            cell("always_driven_a", ""),
            cell("always_driven_b", ""),
        ]
        .join("\n");
        let library = library(&format!("library (t) {{ {UNITS} {cells} }}"));
        let groups = cell_groups(&library);
        assert_eq!(groups.len(), 1);
        let names: Vec<_> = groups[0]
            .cells
            .iter()
            .map(|cell| cell.name.as_str())
            .collect();
        assert_eq!(names, ["always_driven_a", "always_driven_b"]);
    }

    #[test]
    fn a_buffer_candidate_has_only_two_pins_and_always_drives_its_output() {
        let pins = r#"pin (A) { direction : input; }
            pin (Z) { direction : output; function : "A"; }"#;
        let library = library(&format!(
            r#"library (t) {{ {UNITS}
                cell (hidden_bus) {{ {pins} bus (B) {{ direction : input; }} }}
                cell (sequential) {{ {pins} latch (S, SN) {{}} }}
                cell (high_z) {{
                    pin (A) {{ direction : input; }}
                    pin (Z) {{ direction : output; function : "A"; three_state : "!A"; }}
                }}
            }}"#
        ));
        assert!(buffer_cells(&library).is_empty());
    }

    #[test]
    fn an_unassigned_variable_cannot_make_two_outputs_equivalent() {
        let cell = |name: &str, function: &str| {
            format!(
                r#"cell ({name}) {{
                pin (A) {{ direction : input; }}
                pin (H) {{ direction : internal; }}
                pin (Z) {{ direction : output; function : "{function}"; }}
            }}"#
            )
        };
        let library = library(&format!(
            "library (t) {{ {UNITS} {} {} }}",
            cell("buffer", "A"),
            cell("conditional", "A ^ H")
        ));
        assert!(cell_groups(&library).is_empty());
    }

    #[test]
    fn cell_group_tables_cover_every_sequential_group() {
        let cell = |name: &str, state: &str, inverse: &str, q: &str, feedback: &str| {
            format!(
                r#"cell ({name}) {{
                pin (D) {{ direction : input; }} pin (C) {{ direction : input; }}
                ff (F, FN) {{ clocked_on : "C"; next_state : "{feedback}"; }}
                latch ({state}, {inverse}) {{ enable : "C"; data_in : "D"; }}
                pin (Q) {{ direction : output; function : "{q}"; }}
            }}"#
            )
        };
        let cells = [
            cell("a", "L", "LN", "L", "LN"),
            cell("b", "X", "XN", "X", "XN"),
            cell("different_output", "L", "LN", "LN", "LN"),
            cell("different_feedback", "L", "LN", "L", "L"),
        ]
        .join("\n");
        let library = library(&format!("library (t) {{ {UNITS} {cells} }}"));
        let groups = cell_groups(&library);
        assert_eq!(groups.len(), 1);
        let names: Vec<_> = groups[0]
            .cells
            .iter()
            .map(|cell| cell.name.as_str())
            .collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[test]
    fn cell_groups_compare_secondary_sequential_controls() {
        for (group, primary, secondary) in [
            (
                "ff",
                "clocked_on : \"A\"; next_state : \"D\";",
                "clocked_on_also",
            ),
            ("latch", "enable : \"A\"; data_in : \"D\";", "enable_also"),
        ] {
            let cell = |name: &str, control: &str| {
                format!(
                    r#"cell ({name}) {{
                        pin (A) {{ direction : input; }}
                        pin (B) {{ direction : input; }}
                        pin (D) {{ direction : input; }}
                        pin (Q) {{ direction : output; function : "I"; }}
                        {group} (I, IN) {{ {primary} {control} }}
                    }}"#
                )
            };
            let cells = [
                cell("a", &format!(r#"{secondary} : "!B";"#)),
                cell("b", &format!(r#"{secondary} : "B'";"#)),
                cell("opposite", &format!(r#"{secondary} : "B";"#)),
                cell("single_stage", ""),
            ]
            .join("\n");
            let library = library(&format!("library (t) {{ {UNITS} {cells} }}"));
            let groups = cell_groups(&library);
            assert_eq!(groups.len(), 1, "{group}");
            let names: Vec<_> = groups[0]
                .cells
                .iter()
                .map(|cell| cell.name.as_str())
                .collect();
            assert_eq!(names, ["a", "b"], "{group}");
        }
    }

    #[test]
    fn criticality_is_bounded_for_any_slack() {
        for slack in [-1e6, -1.0, -0.0, 0.0, 1e-9, 50.0, 100.0, 1e6] {
            for exponent in [0.1, 1.0, 3.0] {
                let value = criticality(slack, 100.0, exponent);
                assert!((0.0..=1.0).contains(&value), "{slack} {exponent}: {value}");
            }
        }
        assert_eq!(criticality(150.0, 100.0, 1.0), 0.0);
    }
}
