//! Shared helpers for reading Liberty fixtures and checking source positions.
//!
//! The position helpers count lines and characters from the start of the
//! source, independently of the reader under test.
//!
// Each test binary compiles this module on its own and uses part of it.
#![allow(dead_code)]

use std::error::Error;
use std::fs;
use std::path::Path;

use chronos::liberty::{Pos, Span};

type R<T> = Result<T, Box<dyn Error>>;

/// Read a UTF-8 fixture from `tests/fixtures/liberty`.
pub(super) fn liberty_fixture(name: &str) -> R<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/liberty")
        .join(name);
    Ok(fs::read_to_string(&path)?)
}

/// The 1-based line and column of a byte offset.
pub fn line_col(src: &str, offset: usize) -> (usize, usize) {
    let before = &src[..offset];
    let line = before.matches('\n').count() + 1;
    let last_line = before.rsplit_once('\n').map_or(before, |(_, last)| last);
    (line, last_line.chars().count() + 1)
}

/// The position of a byte offset: line, column and offset together.
pub fn pos_at(src: &str, offset: usize) -> Pos {
    let (line, col) = line_col(src, offset);
    Pos { line, col, offset }
}

/// The byte offset of the `n`th (0-based) occurrence of `text`.
pub fn offset_of(src: &str, text: &str, n: usize) -> R<usize> {
    src.match_indices(text)
        .map(|(offset, _)| offset)
        .nth(n)
        .ok_or_else(|| format!("no occurrence #{n} of {text:?}").into())
}

/// The span that covers exactly the `n`th (0-based) occurrence of `text`.
pub fn span_of(src: &str, text: &str, n: usize) -> R<Span> {
    let start = offset_of(src, text, n)?;
    Ok(Span::new(
        pos_at(src, start),
        pos_at(src, start + text.len()),
    ))
}

/// The span of `len` bytes that starts `skip` bytes into the `n`th occurrence
/// of `text`.
pub fn within(src: &str, text: &str, n: usize, skip: usize, len: usize) -> R<Span> {
    let at = span_of(src, text, n)?;
    Ok(Span::new(
        pos_at(src, at.start.offset + skip),
        pos_at(src, at.start.offset + skip + len),
    ))
}

/// The empty span just past the last character of `src`.
pub fn end(src: &str) -> Span {
    Span::at(pos_at(src, src.len()))
}

/// The source a span covers, sliced by its offsets.
pub fn text_at(src: &str, span: Span) -> R<&str> {
    src.get(span.start.offset..span.end.offset)
        .ok_or_else(|| format!("span {span:?} is outside the source").into())
}
