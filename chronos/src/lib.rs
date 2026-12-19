//! `chronos` — from-scratch MIT Rust static timing analysis (STA) and Liberty
//! (`.lib`) cell characterizer.
//!
//! Implemented so far: [`liberty`], the Liberty front end — a tokenizer, a
//! lossless group AST with source spans, and the typed library model read
//! from it — [`nldm`], the NLDM table evaluator, [`netlist`], the structural
//! Verilog netlist reader and its link against a library, [`graph`], the
//! timing graph built from a linked netlist, with topological levels and
//! combinational loop detection, [`sdc`], the SDC constraint reader, and
//! [`spef`], the parasitic RC net reader and Elmore tree delay calculator.

mod cursor;

pub mod graph;
pub mod liberty;
pub mod netlist;
pub mod nldm;
pub mod sdc;
pub mod spef;

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(2 + 2, 4);
    }
}
