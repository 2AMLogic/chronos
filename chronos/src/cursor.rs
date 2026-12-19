//! A byte cursor over source text, shared by the lexers of every format.
//!
//! The cursor reads bytes and tracks line, column and offset as it goes, so
//! every token knows its span without a second pass. The
//! [`liberty`](crate::liberty) and [`netlist`](crate::netlist) lexers build on
//! it and keep their own trivia rules and token scanning; the two comment
//! forms they share, `/* ... */` and `// ...`, are read here.

use crate::liberty::{ParseError, Pos, Span};

/// A cursor over the source: the byte to read next, with its position.
pub(crate) struct Cursor<'a> {
    bytes: &'a [u8],
    pos: Pos,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(src: &'a str) -> Self {
        Cursor {
            bytes: src.as_bytes(),
            pos: Pos::START,
        }
    }

    /// The position of the byte to read next.
    pub(crate) fn pos(&self) -> Pos {
        self.pos
    }

    /// The source the cursor reads, as bytes.
    pub(crate) fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub(crate) fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos.offset).copied()
    }

    /// The byte that sits `ahead` positions past the cursor.
    pub(crate) fn peek_ahead(&self, ahead: usize) -> Option<u8> {
        self.bytes.get(self.pos.offset + ahead).copied()
    }

    /// Consumes one byte, keeping the cursor's line, column and offset current.
    ///
    /// Columns count characters, so the continuation bytes of a multibyte
    /// UTF-8 character do not take a column of their own.
    pub(crate) fn bump(&mut self) {
        if let Some(byte) = self.peek() {
            self.pos.offset += 1;
            if byte == b'\n' {
                self.pos.line += 1;
                self.pos.col = 1;
            } else if byte & 0xC0 != 0x80 {
                self.pos.col += 1;
            }
        }
    }

    /// Moves the cursor back to `pos`, an earlier position it has read through.
    pub(crate) fn rewind_to(&mut self, pos: Pos) {
        self.pos = pos;
    }

    pub(crate) fn error(&self, start: Pos, message: impl Into<String>) -> ParseError {
        ParseError::new(Span::new(start, self.pos), message)
    }

    /// Consumes `/* ... */`, counting the lines it spans.
    pub(crate) fn skip_block_comment(&mut self) -> Result<(), ParseError> {
        let start = self.pos;
        self.bump();
        self.bump();
        while !(self.peek() == Some(b'*') && self.peek_ahead(1) == Some(b'/')) {
            if self.peek().is_none() {
                return Err(self.error(start, "unterminated block comment"));
            }
            self.bump();
        }
        self.bump();
        self.bump();
        Ok(())
    }

    /// Consumes `// ...` up to, not including, the line break.
    pub(crate) fn skip_line_comment(&mut self) {
        self.bump();
        self.bump();
        while self.peek().is_some_and(|byte| byte != b'\n') {
            self.bump();
        }
    }
}
