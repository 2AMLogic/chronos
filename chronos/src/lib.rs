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
//! register-to-register setup and hold checks and with the recovery and
//! removal checks of asynchronous resets, on ideal or propagated clocks, and
//! with the `set_false_path` and `set_multicycle_path` timing exceptions.
//! The `set_max_delay` and `set_min_delay` bounds are not analyzed. The
//! analysis matches the five fixtures without parasitics (`inv_chain`,
//! `comb_mux_adder`, `reg_to_reg`, `async_reset`, `false_reconverge`).
//! With a SPEF file it takes the net load and, by default, the Elmore wire
//! delay from the extracted RC trees and matches the hand derivation of a
//! sixth fixture, `rc_pipeline`, where a transition does not degrade along a
//! wire; [`sta::WireModel::TwoMoment`] propagates the two-moment delay instead
//! and
//! degrades the slew along a wire, putting the slews of the library, which it
//! reads with [`liberty::SlewThresholds`], on the thresholds of the wire's
//! step response and back.
//! [`sdf`] writes the delays and the checks an analysis states as an SDF 3.0
//! file, for back-annotation.

mod cursor;

pub mod graph;
pub mod liberty;
pub mod netlist;
pub mod nldm;
pub mod sdc;
pub mod sdf;
pub mod spef;
pub mod sta;

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(2 + 2, 4);
    }
}
