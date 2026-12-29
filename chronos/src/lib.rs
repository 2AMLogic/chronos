//! `chronos` — from-scratch MIT Rust static timing analysis (STA) and Liberty
//! (`.lib`) cell characterizer.
//!
//! Implemented so far: [`liberty`], the Liberty front end — a tokenizer, a
//! lossless group AST with source spans, and the typed library model read
//! from it — [`nldm`], the NLDM table evaluator, [`netlist`], the structural
//! Verilog netlist reader and its link against a library, [`graph`], the
//! timing graph built from a linked netlist, with topological levels and
//! combinational loop detection, [`sdc`], the SDC constraint reader and the
//! typed constraint model it builds, [`spef`], the parasitic RC net reader
//! and RC tree delay and slew calculator, and [`sta`], the static timing analysis
//! of a netlist under parsed SDC or programmatic constraints, with
//! register-to-register setup and hold checks, with the recovery and
//! removal checks of asynchronous resets and with propagation through the
//! `clear` and `preset` arcs of a register, on ideal or propagated clocks, and
//! with `set_false_path`, `set_multicycle_path`, `set_max_delay` and
//! `set_min_delay` timing exceptions. The
//! analysis matches the five fixtures without parasitics (`inv_chain`,
//! `comb_mux_adder`, `reg_to_reg`, `async_reset`, `false_reconverge`), and
//! [`sta::analyze_corners`] times one netlist at several corners, each with
//! a library and a SPEF file of its own, over one timing graph built once,
//! with a merged view of the least slack and the winning corner per
//! endpoint and kind of check.
//! With a SPEF file it takes the net load and, by default, the Elmore wire
//! delay from the extracted RC trees and matches the hand derivation of a
//! sixth fixture, `rc_pipeline`, where a transition does not degrade along a
//! wire; [`sta::WireModel::TwoMoment`] propagates the two-moment delay instead
//! and
//! degrades the slew along a wire, putting the slews of the library, which it
//! reads with [`liberty::SlewThresholds`], on the thresholds of the wire's
//! step response and back, and [`sta::WireModel::EffectiveCapacitance`]
//! times the Elmore wire behind a driver that reads its tables at the
//! effective capacitance of its net, from the pi model of the net's
//! driving-point admittance ([`spef::Net::driving_point_pi`]), which
//! [`sta::WireModel::EffectiveCapacitanceRamp`] does behind a source fitted
//! to the driver's own transition, and
//! [`sta::WireModel::EffectiveCapacitanceRampWire`] does behind that source
//! with the wire timed by the ramp model.
//! [`sdf`] writes the delays and the checks an analysis states as an SDF 3.0
//! file, for back-annotation. The analysis also states the least slack over
//! the timed paths through every pin, and [`pnr_guidance`] reads that into
//! the criticality of each net, the headroom of its load and its slews to
//! the drive limits of the library, and the cells that can stand in for one
//! another, for timing-driven placement and routing. [`diagnostics`] reads it
//! into slack histograms and per-stage breakdowns of the worst paths.
//! [`timing_model`] writes a block as a black-box Liberty cell: two NLDM
//! views, one per analysis, and a JSON summary of the checks the model
//! hides, extracted by timing the block itself.

mod corner_workers;
mod cursor;
#[cfg(test)]
mod test_ngspice;

#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod cli;
pub mod diagnostics;
pub mod graph;
pub mod liberty;
pub mod netlist;
pub mod nldm;
pub mod pnr_guidance;
pub mod sdc;
pub mod sdf;
pub mod spef;
pub mod sta;
pub mod timing_model;
