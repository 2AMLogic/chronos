//! Tokenize one SPEF record at a time, retaining absolute source spans.

use super::ParseError;
use crate::cursor::Cursor;
use crate::liberty::Span;

#[derive(Clone, Copy)]
pub(super) struct Word<'a> {
    pub text: &'a str,
    pub span: Span,
}

impl Word<'_> {
    pub fn error(self, message: impl Into<String>) -> ParseError {
        ParseError::new(self.span, message)
    }
}

pub(super) struct Record<'a> {
    pub key: Word<'a>,
    pub args: Vec<Word<'a>>,
}

impl<'a> Record<'a> {
    pub fn fields<const N: usize>(&self) -> Result<[Word<'a>; N], ParseError> {
        self.args.as_slice().try_into().map_err(|_| {
            let span = self.args.get(N).map_or_else(
                || Span::at(self.args.last().unwrap_or(&self.key).span.end),
                |extra| extra.span,
            );
            ParseError::new(span, format!("expected {N} fields after {}", self.key.text))
        })
    }
}

pub(super) struct Records<'a> {
    src: &'a str,
    cur: Cursor<'a>,
}

impl<'a> Records<'a> {
    pub fn new(src: &'a str) -> Self {
        Self {
            src,
            cur: Cursor::new(src),
        }
    }

    pub fn eof(&self) -> Span {
        Span::at(self.cur.pos())
    }

    pub fn next(&mut self) -> Result<Option<Record<'a>>, ParseError> {
        let mut record: Option<Record<'a>> = None;
        while let Some(byte) = self.cur.peek() {
            match byte {
                b'\n' | b'\r' => {
                    self.cur.bump();
                    if record.is_some() {
                        break;
                    }
                }
                b if b.is_ascii_whitespace() => self.cur.bump(),
                b'/' if self.cur.peek_ahead(1) == Some(b'/') => self.cur.skip_line_comment(),
                b'/' if self.cur.peek_ahead(1) == Some(b'*') => {
                    let line = self.cur.pos().line;
                    self.cur.skip_block_comment()?;
                    if record.is_some() && self.cur.pos().line != line {
                        break;
                    }
                }
                _ => {
                    let word = self.word()?;
                    match &mut record {
                        Some(row) => row.args.push(word),
                        None => {
                            record = Some(Record {
                                key: word,
                                args: Vec::new(),
                            })
                        }
                    }
                }
            }
        }
        Ok(record)
    }

    fn word(&mut self) -> Result<Word<'a>, ParseError> {
        let start = self.cur.pos();
        let quoted = self.cur.peek() == Some(b'"');
        if quoted {
            self.cur.bump();
        }
        let content = self.cur.pos().offset;
        while let Some(byte) = self.cur.peek() {
            if (quoted && byte == b'"')
                || byte == b'\n'
                || byte == b'\r'
                || (!quoted && byte.is_ascii_whitespace())
            {
                break;
            }
            self.cur.bump();
            if byte == b'\\' && self.cur.peek().is_some_and(|c| !matches!(c, b'\n' | b'\r')) {
                self.cur.bump();
            }
        }
        let end = self.cur.pos().offset;
        if quoted {
            if self.cur.peek() != Some(b'"') {
                return Err(self.cur.error(start, "unterminated SPEF string"));
            }
            self.cur.bump();
        }
        Ok(Word {
            text: &self.src[content..end],
            span: Span::new(start, self.cur.pos()),
        })
    }
}
