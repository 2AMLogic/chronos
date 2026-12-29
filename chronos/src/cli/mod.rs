//! The JSON documents the `chronos` command writes.
//!
//! - [`report`]: the timing report schema, with the conversion of a
//!   `chronos::sta` result into it.
//! - [`guidance`]: the timing-guidance schema, with the conversion of a
//!   `chronos::pnr_guidance` result into it.
//!
//! Each format is defined here once. `chronos-harness` re-exports both
//! modules under its own name.

pub mod guidance;
pub mod report;
