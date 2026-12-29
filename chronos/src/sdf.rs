//! Writer for the Standard Delay Format, SDF version 3.0: the delays and the
//! check values of an analysis as a back-annotation states them.
//!
//! The format is the one published as *Standard Delay Format Specification,
//! Version 3.0* (Open Verilog International, May 1995), which IEEE Std 1497
//! standardised. [`write`] turns the [`Annotations`] of a [`TimingResult`]
//! into the text of one file. Reading SDF is not implemented.
//!
//! [`TimingResult`]: crate::sta::TimingResult
//!
//! # What the file states
//!
//! The header names the version, the module, the hierarchy divider `/` and
//! the time scale, `1ps`: the analysis works in picoseconds. It states no
//! date, vendor, program, version, voltage, process or temperature, so that
//! the same analysis gives the same bytes.
//!
//! * **Delays.** One `CELL` for each instance with a timed arc, with one
//!   `IOPATH` for the arcs from each of its pins to another, and one `CELL`
//!   for the module itself with one `INTERCONNECT` for each load terminal an
//!   extracted net bit delays. An `IOPATH` gives a rising and a falling
//!   delay at its output pin, an `INTERCONNECT` one delay where the two are
//!   equal, under both analyses, and the two where they differ. Which delay is
//!   stated, and at which transition its table is read, is set out with
//!   [`Annotations`]. Three-state control arcs are omitted because these
//!   two-delay entries cannot encode transitions to and from high impedance.
//! * **Checks.** The `CELL` of an instance with a check holds a
//!   `TIMINGCHECK` with one `SETUP`, `HOLD`, `RECOVERY` or `REMOVAL` entry
//!   per check and data edge: `(posedge D) (posedge CK)`,
//!   `(negedge D) (posedge CK)`, and with `negedge CK` for a check at a
//!   falling clock edge. A recovery or removal check has an entry for each
//!   data edge whose table the cell states, as a reset pin states one alone.
//!   Non-sequential checks use `SETUP` and `HOLD` on the checked data edge
//!   and the positive edge of the related pin when a clock reaches it.
//! * **Triples.** Every value is a triple `(min::max)`. The min end is what
//!   the `Min` analysis states and the max end what the `Max` analysis
//!   states; the typical value is left empty, since the analysis computes
//!   none. A wire states the same delay at both ends unless its wire model
//!   makes the delay depend on the slew at the driver. An output edge or a
//!   check end that no arrival reaches is an empty triple, `()`, which
//!   annotates nothing; an entry that states nothing at all is left out.
//!   Every number is written with six decimals.
//! * **Hierarchy.** An instance inside module instances is written as its
//!   path, `u_sub/u_leaf`, the divider between two levels not escaped.
//! * **Names.** An instance, a port, a pin and a hierarchical path are
//!   written bare when each of their parts is a simple identifier: not
//!   empty, starting with a letter, `_` or `$`, and made of letters, digits,
//!   `_`, `$`, `[` and `]`, so that a bus bit such as `data[3]` is bare.
//!   Any other name is written in double quotes with a backslash before each
//!   backslash and each double quote of the name, and before each hierarchy
//!   divider that is part of the name. An instance whose Verilog spelling
//!   is an escaped identifier is written in that spelling, with its
//!   backslash doubled. The module and the cell types are always quoted.
//! * **Not written.** A condition on an arc (`COND`), `PATHPULSE`, and
//!   anything but absolute delays.
//!
//! Equal annotations of equal netlists give equal bytes.
//!
//! Nothing here panics on input. An entry of `annotations` that does not fit
//! `netlist` is a [`SdfError`].
//!
//! # Examples
//!
//! ```
//! use chronos::liberty::{parse as parse_library, Library};
//! use chronos::netlist::{link, parse};
//! use chronos::sta::{
//!     analyze, Clock, ClockPropagation, InputConstraint, InputReference, OutputConstraint, TimingConstraints,
//! };
//!
//! let library_src = r#"
//!   library (demo) {
//!     time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
//!     current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
//!     lu_table_template (t) {
//!       variable_1 : input_net_transition;
//!       index_1 ( "5.0, 50.0" );
//!     }
//!     cell (INV) {
//!       pin (A) { direction : input; capacitance : 2.0; }
//!       pin (ZN) {
//!         direction : output;
//!         timing () {
//!           related_pin : "A"; timing_sense : negative_unate;
//!           cell_rise (t) { values ( "22.0, 40.0" ); }
//!           cell_fall (t) { values ( "16.5, 30.0" ); }
//!           rise_transition (t) { values ( "11.0, 20.0" ); }
//!           fall_transition (t) { values ( "11.0, 20.0" ); }
//!         }
//!       }
//!     }
//!   }
//! "#;
//! let library = Library::from_ast(&parse_library(library_src)?)?;
//! let netlist_src =
//!     "module top (a, b);\n  input a;\n  output b;\n  INV u1 (.A(a), .ZN(b));\nendmodule\n";
//! let netlist = link(&parse(netlist_src)?.modules[0], &library)?;
//!
//! let constraints = TimingConstraints {
//!     clock_groups: Vec::new(),
//!     interclock_uncertainty: Default::default(),
//!     exceptions: Vec::new(),
//!     derate: Default::default(),
//!     disabled: Vec::new(),
//!     case_values: Vec::new(),
//!     clock_gating: Default::default(),
//!     drive_limits: Default::default(),
//!     clocks: [(
//!         "vclk".to_owned(),
//!         Clock {
//!             period: 100.0,
//!             waveform: vec![0.0, 50.0],
//!             propagation: ClockPropagation::Ideal,
//!             sources: Vec::new(),
//!             ..Default::default()
//!         },
//!     )].into(),
//!     inputs: [(
//!         "a".to_owned(),
//!         InputConstraint {
//!             arrival_min: 10.0,
//!             arrival_max: 10.0,
//!             transition_rise: 10.0,
//!             transition_fall: 10.0,
//!             driving_cell: Default::default(),
//!             reference: InputReference::clock("vclk"),
//!         },
//!     )].into(),
//!     outputs: [(
//!         "b".to_owned(),
//!         OutputConstraint {
//!             clock: "vclk".to_owned(),
//!             delay_min: 1.0,
//!             delay_max: 5.0,
//!             pin_load: 3.0,
//!         },
//!     )].into(),
//!     wire_caps: Default::default(),
//! };
//! let timing = analyze(&netlist, &constraints)?;
//! let file = chronos::sdf::write(&netlist, &timing.annotations)?;
//!
//! // The inverter rises after 20 + 0.4 * 10 ps and falls after 15 + 0.3 * 10 ps,
//! // at the 10 ps transition of `a`, the same under both analyses.
//! let lines: Vec<&str> = file.lines().collect();
//! assert_eq!(
//!     lines,
//!     [
//!         "(DELAYFILE",
//!         " (SDFVERSION \"3.0\")",
//!         " (DESIGN \"top\")",
//!         " (DIVIDER /)",
//!         " (TIMESCALE 1ps)",
//!         " (CELL",
//!         "  (CELLTYPE \"INV\")",
//!         "  (INSTANCE u1)",
//!         "  (DELAY",
//!         "   (ABSOLUTE",
//!         "    (IOPATH A ZN (24.000000::24.000000) (18.000000::18.000000))",
//!         "   )",
//!         "  )",
//!         " )",
//!         ")",
//!     ]
//! );
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::fmt;

use crate::liberty::TimingType;
use crate::netlist::{bit_name, Netlist, Terminal};
use crate::sta::{Annotations, MinMax};

/// The decimals every number of the file is written with.
const DECIMALS: usize = 6;

/// Writes the `annotations` of an analysis of `netlist` as an SDF 3.0 file.
///
/// # Errors
///
/// Returns a [`SdfError::Unknown`] when an entry names an instance, a pin or
/// a net bit that `netlist` does not have, and a [`SdfError::Check`] for a
/// check that is none of the four the analysis times.
pub fn write(netlist: &Netlist<'_>, annotations: &Annotations) -> Result<String, SdfError> {
    let mut out = String::from("(DELAYFILE\n");
    let quoted = |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
    out.push_str(&format!(
        " (SDFVERSION \"3.0\")\n (DESIGN {})\n (DIVIDER /)\n (TIMESCALE 1ps)\n",
        quoted(&netlist.module)
    ));
    let wires: Vec<String> = annotations
        .wires
        .iter()
        .map(|wire| {
            if netlist.nets.get(wire.net.0).is_none() {
                return Err(unknown(format!("net bit {}", wire.net.0)));
            }
            let delays = if wire.rise == wire.fall {
                triple(&wire.rise)
            } else {
                format!("{} {}", triple(&wire.rise), triple(&wire.fall))
            };
            Ok(format!(
                "    (INTERCONNECT {} {} {})\n",
                terminal(netlist, wire.driver)?,
                terminal(netlist, wire.load)?,
                delays
            ))
        })
        .collect::<Result<_, SdfError>>()?;
    if !wires.is_empty() {
        out.push_str(&format!(
            " (CELL\n  (CELLTYPE {})\n  (INSTANCE)\n  (DELAY\n   (ABSOLUTE\n",
            quoted(&netlist.module)
        ));
        out.extend(wires);
        out.push_str("   )\n  )\n )\n");
    }
    for cell in &annotations.cells {
        let instance = netlist
            .instances
            .get(cell.instance)
            .ok_or_else(|| unknown(format!("instance {}", cell.instance)))?;
        let pin = |index: usize| {
            instance
                .pins
                .get(index)
                .map(|connection| connection.pin.name.as_str())
                .ok_or_else(|| unknown(format!("pin {index} of instance {}", instance.name)))
        };
        let mut delays = String::new();
        for arc in &cell.arcs {
            delays.push_str(&format!(
                "    (IOPATH {} {} {} {})\n",
                name(pin(arc.from)?),
                name(pin(arc.to)?),
                triple(&arc.rise),
                triple(&arc.fall)
            ));
        }
        let mut checks = String::new();
        for check in &cell.checks {
            let (pin, related) = (pin(check.pin)?, pin(check.related)?);
            let (kind, clock) = keyword(check.timing_type).ok_or_else(|| SdfError::Check {
                instance: instance.name.clone(),
                pin: pin.to_owned(),
                timing_type: check.timing_type,
            })?;
            for (edge, value) in [("posedge", &check.rise), ("negedge", &check.fall)] {
                if !value.is_stated() {
                    continue;
                }
                checks.push_str(&format!(
                    "    ({kind} ({edge} {}) ({clock} {}) {})\n",
                    name(pin),
                    name(related),
                    triple(value)
                ));
            }
        }
        if delays.is_empty() && checks.is_empty() {
            continue;
        }
        out.push_str(&format!(
            " (CELL\n  (CELLTYPE {})\n  (INSTANCE {})\n",
            quoted(&instance.cell.name),
            instance_name(netlist, cell.instance, None)
        ));
        if !delays.is_empty() {
            out.push_str("  (DELAY\n   (ABSOLUTE\n");
            out.push_str(&delays);
            out.push_str("   )\n  )\n");
        }
        if !checks.is_empty() {
            out.push_str("  (TIMINGCHECK\n");
            out.push_str(&checks);
            out.push_str("  )\n");
        }
        out.push_str(" )\n");
    }
    out.push_str(")\n");
    Ok(out)
}

/// Why the annotations of an analysis cannot be written for a netlist.
#[derive(Debug, Clone, PartialEq)]
pub enum SdfError {
    /// An entry names an instance, a pin or a net bit that the netlist does
    /// not have.
    Unknown {
        /// What the entry names: `instance 3`, `pin 5 of instance u1`,
        /// `net bit 2`.
        what: String,
    },
    /// A check is neither a setup, a hold, a recovery nor a removal check.
    Check {
        /// The instance the check sits on, as the netlist spells it.
        instance: String,
        /// The checked pin, as the library spells it.
        pin: String,
        /// The check.
        timing_type: TimingType,
    },
}

impl fmt::Display for SdfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown { what } => write!(f, "the annotations name {what}, which the netlist does not have"),
            Self::Check {
                instance,
                pin,
                timing_type,
            } => write!(
                f,
                "the check on pin {pin:?} of instance {instance:?} is {timing_type:?}, not a setup, hold, recovery or removal check"
            ),
        }
    }
}

impl std::error::Error for SdfError {}

fn unknown(what: String) -> SdfError {
    SdfError::Unknown { what }
}

/// The SDF keyword of a setup, hold, recovery or removal check, and the
/// clock edge it is sensitive to; `None` for any other check.
fn keyword(timing_type: TimingType) -> Option<(&'static str, &'static str)> {
    Some(match timing_type {
        TimingType::SetupRising | TimingType::NonSeqSetupRising => ("SETUP", "posedge"),
        TimingType::SetupFalling => ("SETUP", "negedge"),
        TimingType::HoldRising | TimingType::NonSeqHoldRising => ("HOLD", "posedge"),
        TimingType::HoldFalling => ("HOLD", "negedge"),
        TimingType::RecoveryRising => ("RECOVERY", "posedge"),
        TimingType::RecoveryFalling => ("RECOVERY", "negedge"),
        TimingType::RemovalRising => ("REMOVAL", "posedge"),
        TimingType::RemovalFalling => ("REMOVAL", "negedge"),
        _ => return None,
    })
}

/// `value` as a triple `(min::max)`, or `()` where it states nothing.
fn triple(value: &MinMax) -> String {
    match (value.min, value.max) {
        (None, None) => "()".to_owned(),
        (min, max) => format!(
            "({}::{})",
            min.map_or_else(String::new, number),
            max.map_or_else(String::new, number)
        ),
    }
}

/// `value` with [`DECIMALS`] decimals. A value that rounds to zero is
/// written without its sign.
fn number(value: f64) -> String {
    let text = format!("{value:.DECIMALS$}");
    let digits = text.trim_start_matches('-');
    if text.starts_with('-') && digits.chars().all(|c| c == '0' || c == '.') {
        digits.to_owned()
    } else {
        text
    }
}

/// Whether `name` is written bare: not empty, starting with a letter, `_`
/// or `$`, and made of letters, digits, `_`, `$`, `[` and `]`.
fn is_bare(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'_' | b'$'))
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'[' | b']'))
}

/// One identifier as the file writes it.
fn name(identifier: &str) -> String {
    if is_bare(identifier) {
        identifier.to_owned()
    } else {
        path(&[identifier])
    }
}

/// The parts of a hierarchical name, joined by the divider: bare when every
/// part is a simple identifier, otherwise in double quotes with the divider
/// that is part of a part escaped.
fn path(parts: &[&str]) -> String {
    if parts.iter().all(|part| is_bare(part)) {
        return parts.join("/");
    }
    let escaped: Vec<String> = parts
        .iter()
        .map(|part| {
            part.replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('/', "\\/")
        })
        .collect();
    format!("\"{}\"", escaped.join("/"))
}

/// A port bit or an instance pin as the file writes it inside the module's
/// `CELL`: the port, or the instance and the pin.
fn terminal(netlist: &Netlist<'_>, terminal: Terminal) -> Result<String, SdfError> {
    match terminal {
        Terminal::Port(net) => Ok(name(
            &netlist
                .nets
                .get(net.0)
                .ok_or_else(|| unknown(format!("net bit {}", net.0)))?
                .name,
        )),
        Terminal::Pin {
            instance: index,
            pin,
        } => {
            let instance = netlist
                .instances
                .get(index)
                .ok_or_else(|| unknown(format!("instance {index}")))?;
            let pin = instance
                .pins
                .get(pin)
                .ok_or_else(|| unknown(format!("pin {pin} of instance {}", instance.name)))?;
            Ok(instance_name(netlist, index, Some(&pin.pin.name)))
        }
    }
}

/// The path of instance `instance`, and of its pin `pin` if one is given, as
/// the file writes it.
fn instance_name(netlist: &Netlist<'_>, instance: usize, pin: Option<&str>) -> String {
    let parts: Vec<String> = netlist
        .instance_path(instance)
        .iter()
        .map(|part| bit_name(part, None))
        .collect();
    let mut parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    parts.extend(pin);
    path(&parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delay_is_a_triple_without_a_typical_value() {
        let both = MinMax {
            min: Some(24.6),
            max: Some(32.8),
        };
        assert_eq!(triple(&both), "(24.600000::32.800000)");
        assert_eq!(
            triple(&MinMax {
                min: Some(1.5),
                max: None
            }),
            "(1.500000::)"
        );
        assert_eq!(
            triple(&MinMax {
                min: None,
                max: Some(102.79)
            }),
            "(::102.790000)"
        );
        assert_eq!(triple(&MinMax::default()), "()");
    }

    #[test]
    fn a_number_has_six_decimals_and_no_negative_zero() {
        assert_eq!(number(32.275), "32.275000");
        assert_eq!(number(-1.5), "-1.500000");
        assert_eq!(number(-0.0), "0.000000");
        assert_eq!(number(-1e-9), "0.000000");
        assert_eq!(number(-4.9e-7), "0.000000");
        assert_eq!(number(-6e-7), "-0.000001");
        assert_eq!(number(167.4319999), "167.432000");
    }

    #[test]
    fn a_simple_identifier_is_bare_and_any_other_name_is_quoted() {
        for bare in ["a", "u1", "ZN", "_x", "$y", "data[3]", "a_1[B]"] {
            assert!(is_bare(bare), "{bare}");
            assert_eq!(name(bare), bare);
        }
        assert_eq!(path(&["u1", "ZN"]), "u1/ZN");
        assert_eq!(path(&["\\blk/u1 ", "A"]), "\"\\\\blk\\/u1 /A\"");
        for quoted in [
            "",
            "1u",
            "in 1",
            "a.b",
            "u1/x",
            "\\u1 ",
            "say \"hi\"",
            "naïve",
            "a{b}",
        ] {
            assert!(!is_bare(quoted), "{quoted}");
        }
        assert_eq!(name("u1/x"), "\"u1\\/x\"");
        assert_eq!(name("\\u1 "), "\"\\\\u1 \"");
        assert_eq!(name("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(name("a\\b"), "\"a\\\\b\"");
        assert_eq!(name(""), "\"\"");
        assert_eq!(path(&["a", "b/c", "d"]), "\"a/b\\/c/d\"");
    }

    #[test]
    fn each_timed_check_has_its_keyword() {
        assert_eq!(keyword(TimingType::SetupRising), Some(("SETUP", "posedge")));
        assert_eq!(
            keyword(TimingType::SetupFalling),
            Some(("SETUP", "negedge"))
        );
        assert_eq!(keyword(TimingType::HoldRising), Some(("HOLD", "posedge")));
        assert_eq!(keyword(TimingType::HoldFalling), Some(("HOLD", "negedge")));
        assert_eq!(
            keyword(TimingType::RecoveryRising),
            Some(("RECOVERY", "posedge"))
        );
        assert_eq!(
            keyword(TimingType::RecoveryFalling),
            Some(("RECOVERY", "negedge"))
        );
        assert_eq!(
            keyword(TimingType::RemovalRising),
            Some(("REMOVAL", "posedge"))
        );
        assert_eq!(
            keyword(TimingType::RemovalFalling),
            Some(("REMOVAL", "negedge"))
        );
        assert_eq!(keyword(TimingType::Clear), None);
        assert_eq!(keyword(TimingType::MinimumPeriod), None);
    }

    #[test]
    fn an_error_names_what_does_not_fit() {
        let error = SdfError::Unknown {
            what: "pin 5 of instance u1".to_owned(),
        };
        assert_eq!(
            error.to_string(),
            "the annotations name pin 5 of instance u1, which the netlist does not have"
        );
        let error = SdfError::Check {
            instance: "ff1".to_owned(),
            pin: "Q".to_owned(),
            timing_type: TimingType::Clear,
        };
        assert_eq!(
            error.to_string(),
            "the check on pin \"Q\" of instance \"ff1\" is Clear, not a setup, hold, recovery or removal check"
        );
    }
}
