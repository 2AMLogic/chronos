//! `chronos` — from-scratch MIT Rust static timing analysis (STA) and Liberty
//! (`.lib`) cell characterizer.
//!
//! Implemented so far: [`liberty`], the Liberty front end — a tokenizer, a
//! lossless group AST with source spans, and the typed library model read
//! from it — and [`nldm`], the NLDM table evaluator.

pub mod liberty;
pub mod nldm;

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(2 + 2, 4);
    }
}
