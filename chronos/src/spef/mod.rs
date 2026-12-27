//! Distributed RC networks from the Standard Parasitic Exchange Format
//! (IEEE Std 1481-1999, “Standard Parasitic Exchange Format”).
//!
//! [`parse`] reads scalar-valued, record-oriented `*D_NET` blocks. Names retain
//! hierarchy, bus bits, and escape characters after name-map expansion. Each
//! net owns its connections, capacitors and resistors in source order.
//! Time is in ps, capacitance in fF, and resistance in ohms.
//!
//! The reader skips `*POWER_NETS`, `*GROUND_NETS`, `*PHYSICAL_PORTS`,
//! `*DEFINE` and `*PDEFINE` up to the next keyword. It skips `*R_NET`,
//! `*D_PNET` and `*R_PNET` through their `*END`. A skipped net must end before
//! the next net header or EOF. [`Spef::skipped`] lists each skipped section
//! with its source span, and [`Spef::nets`] holds only the `*D_NET` nets.
//! Unknown top-level records are errors.
//!
//! [`Net::total_cap_ff`] is the extracted NLDM load. [`Net::elmore_delays_ps`]
//! gives the first moment at each load pin for a resistive tree. Each edge on
//! the path from driver to load contributes its resistance times the total
//! capacitance downstream of that edge (W. C. Elmore, J. Appl. Phys. 19,
//! 55–63, 1948). [`Net::two_moment_delays_ps`] adds the 50 % delay and the
//! 10–90 % slew that the first two moments estimate, which are poor at a load
//! near the driver. [`TreeDelay::ramp_response`] gives both behind a driver
//! that switches as a ramp. [`Net::driving_point_pi`] reduces the admittance
//! a tree presents at its root to a pi model. [`crate::sta::analyze_with_options`]
//! propagates any of the three along the paths of a design.

mod elmore;
mod moments;
pub(crate) mod names;
mod parser;
mod ramp;
mod records;

use std::collections::BTreeMap;

use crate::liberty::Span;
pub use crate::liberty::{Direction, ParseError, Scale};
pub use elmore::TreeError;
pub use moments::{combine_slews_ps, PiModel, TreeDelay};
pub use names::NameDelimiters;
pub use parser::parse;
pub use ramp::RampResponse;

/// Parsed SPEF data in file order. Name-map keys omit the leading star.
/// `nets` holds the parsed `*D_NET` nets; `skipped` lists the sections the
/// reader has no model for.
#[derive(Debug, Clone, PartialEq)]
pub struct Spef {
    pub header: Header,
    pub name_map: BTreeMap<u64, String>,
    pub nets: Vec<Net>,
    pub skipped: Vec<Skipped>,
}

/// A top-level section the reader skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// The keyword that opens the section, such as `*POWER_NETS` or `*R_NET`.
    pub name: String,
    /// The skipped records: the keyword through the last entry of the
    /// section, or through the `*END` of a net block.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub version: String,
    pub design: String,
    pub divider: char,
    pub delimiter: char,
    pub bus_delimiter: (char, Option<char>),
    /// Scale to ps.
    pub time: Scale,
    /// Scale to fF.
    pub capacitance: Scale,
    /// Scale to ohms.
    pub resistance: Scale,
    /// Scale to henries.
    pub inductance: Scale,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Net {
    /// Name syntax from the source header, retained for standalone delay calculations.
    pub delimiters: NameDelimiters,
    pub name: String,
    pub declared_cap_ff: f64,
    pub connections: Vec<Connection>,
    pub capacitors: Vec<Capacitor>,
    pub resistors: Vec<Resistor>,
}

impl Net {
    /// Extracted load in fF, counting each grounded or coupled record once.
    pub fn total_cap_ff(&self) -> f64 {
        self.capacitors.iter().map(|c| c.cap_ff).sum()
    }

    /// Signed drift in fF, extracted load minus the value on `*D_NET`.
    pub fn cap_drift_ff(&self) -> f64 {
        self.total_cap_ff() - self.declared_cap_ff
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionKind {
    Port,
    InstancePin,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Connection {
    pub node: String,
    pub kind: ConnectionKind,
    pub direction: Direction,
    /// Optional `*L` annotation, separate from extracted `*CAP` records.
    pub load_ff: Option<f64>,
    /// Optional `*S` rise and fall slews.
    pub slew_ps: Option<[f64; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Capacitor {
    pub node: String,
    /// Opposite terminal for coupling, or ground when absent.
    pub other: Option<String>,
    pub cap_ff: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resistor {
    pub from: String,
    pub to: String,
    pub ohms: f64,
}

#[cfg(test)]
mod tests;
