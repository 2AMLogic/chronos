//! `chronos-harness` — the differential harness that every later timing
//! feature of `chronos` is graded against.
//!
//! The harness computes no timing of its own. It holds:
//!
//! - [`report`]: the JSON timing report schema shared by the engine, the
//!   golden expectations and the oracle, with the conversion of a
//!   `chronos::sta` result into it.
//! - [`compare`]: a tolerance-based comparison of two reports.
//! - [`opensta`]: a black-box adapter that runs OpenSTA's `sta` executable on
//!   a design as a separate process and parses its text report into the same
//!   schema. Nothing of that tool is linked, embedded or vendored here.
//! - [`fixtures`]: paths into the MIT-licensed fixture corpus under
//!   `fixtures/`.
//! - [`corners`]: the corner libraries and parasitics derived from the
//!   shared ones by scaling their numbers, and the three corners every
//!   fixture is timed at.
//! - [`design`]: a fixture of that corpus loaded for `chronos::sta`: its
//!   netlist, its constraints and its analysis, as the examples and the
//!   tests share them. That module calls `chronos::sta` and computes
//!   nothing itself.
//! - [`guidance`]: the JSON timing-guidance schema, with the conversion of
//!   a `chronos::pnr_guidance` result into it.

pub mod compare;
pub mod corners;
pub mod design;
pub mod diagnostics;
pub mod fixtures;
pub mod opensta;

// The two formats are defined beside the `chronos` command that writes them.
pub use chronos::cli::{guidance, report};
