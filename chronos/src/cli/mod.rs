//! The JSON documents the `chronos` command writes.
//!
//! - [`report`]: the timing report schema, with the conversion of a
//!   `chronos::sta` result into it.
//! - [`guidance`]: the timing-guidance schema, with the conversion of a
//!   `chronos::pnr_guidance` result into it.
//! - [`merged_guidance`]: the guidance of one design merged over several
//!   corners.
//!
//! Each format is defined here once. `chronos-harness` re-exports both
//! modules under its own name.

pub mod guidance;
pub mod merged_guidance;
pub mod report;
