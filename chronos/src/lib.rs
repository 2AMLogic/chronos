//! `chronos` — from-scratch MIT Rust static timing analysis (STA) and Liberty
//! (`.lib`) cell characterizer.
//!
//! Implemented so far: [`liberty`], the Liberty front end — a tokenizer and a
//! lossless group AST with source spans.

pub mod liberty;

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_builds() {
        assert_eq!(2 + 2, 4);
    }
}
