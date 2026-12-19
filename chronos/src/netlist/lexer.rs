//! Single-pass lexer for the structural Verilog subset that
//! [`parse`](super::parse) reads.
//!
//! Produces one [`Token`] per identifier, number, string or punctuation
//! character, skipping whitespace and comments. A backtick introduces a
//! time-scale directive or an error at the unsupported directive or macro.
//! An escaped identifier is one token without its backslash. A final
//! [`TokenKind::Eof`] token marks the end. The lexer reads bytes and tracks line, column and offset as
//! it goes, so every token knows its span without a second pass.

use crate::liberty::ParseError;
use crate::liberty::{Pos, Span};

/// What kind of lexeme a [`Token`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    /// A simple identifier or keyword.
    Ident,
    /// An escaped identifier, without its backslash.
    Escaped,
    /// An integer literal: a decimal number or a based literal such as `1'b0`.
    Number,
    /// The time-scale compiler directive.
    Timescale,
    /// A double-quoted string, quotes included.
    String,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Semi,
    Colon,
    Dot,
    /// Any other character, one token each.
    Other(char),
    /// The end of the input. Its span is empty and sits just past the last byte.
    Eof,
}

/// One lexeme: what it is, the source text it covers, and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Token<'a> {
    pub kind: TokenKind,
    pub text: &'a str,
    pub span: Span,
}

impl Token<'static> {
    /// A stand-in for a token past the end of the stream, shaped like the
    /// end-of-input token of an empty file.
    pub(crate) const END: Token<'static> = Token {
        kind: TokenKind::Eof,
        text: "",
        span: Span::at(Pos::START),
    };
}

/// Splits `src` into tokens, ending with an [`TokenKind::Eof`] token.
///
/// # Errors
///
/// Returns an error for an unterminated string or block comment, a backslash
/// that starts no escaped identifier, or a control character outside strings
/// and comments.
pub(crate) fn tokenize(src: &str) -> Result<Vec<Token<'_>>, ParseError> {
    let mut lexer = Lexer::new(src);
    let mut tokens = Vec::new();
    loop {
        lexer.skip_trivia()?;
        let start = lexer.pos;
        let Some(byte) = lexer.peek() else {
            tokens.push(Token {
                kind: TokenKind::Eof,
                text: "",
                span: Span::at(start),
            });
            return Ok(tokens);
        };
        let mut skip = 0;
        let kind = match byte {
            b'\\' => {
                lexer.scan_escaped()?;
                skip = 1;
                TokenKind::Escaped
            }
            b'"' => {
                lexer.scan_string()?;
                TokenKind::String
            }
            b'0'..=b'9' => {
                lexer.scan_number();
                TokenKind::Number
            }
            b'`' => {
                lexer.bump();
                lexer.scan_ident();
                if &lexer.bytes[start.offset..lexer.pos.offset] != b"`timescale" {
                    return Err(lexer.error(start, "unsupported Verilog directive or macro"));
                }
                TokenKind::Timescale
            }
            b'_' | b'a'..=b'z' | b'A'..=b'Z' => {
                lexer.scan_ident();
                TokenKind::Ident
            }
            _ => match punctuation(byte) {
                Some(kind) => {
                    lexer.bump();
                    kind
                }
                None if byte.is_ascii_control() => {
                    return Err(
                        lexer.error(start, format!("unexpected control character 0x{byte:02X}"))
                    );
                }
                None => TokenKind::Other(lexer.scan_char()),
            },
        };
        let end = lexer.pos;
        let text = src
            .get(start.offset + skip..end.offset)
            .ok_or_else(|| lexer.error(start, "a token does not end on a character boundary"))?;
        tokens.push(Token {
            kind,
            text,
            span: Span::new(start, end),
        });
    }
}

/// The token a punctuation byte stands for.
fn punctuation(byte: u8) -> Option<TokenKind> {
    match byte {
        b'(' => Some(TokenKind::LParen),
        b')' => Some(TokenKind::RParen),
        b'[' => Some(TokenKind::LBracket),
        b']' => Some(TokenKind::RBracket),
        b',' => Some(TokenKind::Comma),
        b';' => Some(TokenKind::Semi),
        b':' => Some(TokenKind::Colon),
        b'.' => Some(TokenKind::Dot),
        _ => None,
    }
}

const MALFORMED_ESCAPE: &str =
    "malformed escaped identifier: a backslash must be followed by printable characters";

/// A cursor over the source: the byte to read next, with its position.
struct Lexer<'a> {
    bytes: &'a [u8],
    pos: Pos,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Lexer {
            bytes: src.as_bytes(),
            pos: Pos::START,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos.offset).copied()
    }

    /// The byte that sits `ahead` positions past the cursor.
    fn peek_ahead(&self, ahead: usize) -> Option<u8> {
        self.bytes.get(self.pos.offset + ahead).copied()
    }

    /// Consumes one byte, keeping the cursor's line, column and offset current.
    ///
    /// Columns count characters, so the continuation bytes of a multibyte
    /// UTF-8 character do not take a column of their own.
    fn bump(&mut self) {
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

    fn error(&self, start: Pos, message: impl Into<String>) -> ParseError {
        ParseError::new(Span::new(start, self.pos), message)
    }

    /// Consumes whitespace and comments.
    fn skip_trivia(&mut self) -> Result<(), ParseError> {
        loop {
            match self.peek() {
                Some(byte) if byte.is_ascii_whitespace() => self.bump(),
                Some(b'/') if self.peek_ahead(1) == Some(b'*') => self.skip_block_comment()?,
                Some(b'/') if self.peek_ahead(1) == Some(b'/') => self.skip_line_comment(),
                _ => return Ok(()),
            }
        }
    }

    /// Consumes `/* ... */`, counting the lines it spans.
    fn skip_block_comment(&mut self) -> Result<(), ParseError> {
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
    fn skip_line_comment(&mut self) {
        self.bump();
        self.bump();
        self.skip_to_eol();
    }

    fn skip_to_eol(&mut self) {
        while self.peek().is_some_and(|byte| byte != b'\n') {
            self.bump();
        }
    }

    /// Consumes `\name `, the name running to the next white space.
    fn scan_escaped(&mut self) -> Result<(), ParseError> {
        let start = self.pos;
        self.bump();
        if !self
            .peek()
            .is_some_and(|byte| (0x21..=0x7E).contains(&byte))
        {
            return Err(self.error(start, MALFORMED_ESCAPE));
        }
        while self
            .peek()
            .is_some_and(|byte| (0x21..=0x7E).contains(&byte))
        {
            self.bump();
        }
        Ok(())
    }

    /// Consumes `"..."`. A backslash escapes the character after it; a line
    /// break that is not escaped means the string was never closed.
    fn scan_string(&mut self) -> Result<(), ParseError> {
        let start = self.pos;
        self.bump();
        loop {
            match self.peek() {
                Some(b'"') => {
                    self.bump();
                    return Ok(());
                }
                Some(b'\\') => {
                    self.bump();
                    self.bump();
                }
                None | Some(b'\n') => return Err(self.error(start, "unterminated string literal")),
                Some(_) => self.bump(),
            }
        }
    }

    /// Consumes a decimal number, or a based literal such as `8'hFF` that
    /// follows a decimal size.
    fn scan_number(&mut self) {
        self.skip_digits();
        if self.peek() == Some(b'\'') {
            let signed = usize::from(matches!(self.peek_ahead(1), Some(b's' | b'S')));
            if matches!(
                self.peek_ahead(1 + signed),
                Some(b'b' | b'B' | b'o' | b'O' | b'd' | b'D' | b'h' | b'H')
            ) {
                for _ in 0..=1 + signed {
                    self.bump();
                }
                while self.peek().is_some_and(|byte| {
                    byte.is_ascii_hexdigit()
                        || matches!(byte, b'_' | b'x' | b'X' | b'z' | b'Z' | b'?')
                }) {
                    self.bump();
                }
            }
        }
    }

    fn skip_digits(&mut self) {
        while self
            .peek()
            .is_some_and(|byte| byte.is_ascii_digit() || byte == b'_')
        {
            self.bump();
        }
    }

    /// Consumes a simple identifier: letters, digits, `_` and `$`.
    fn scan_ident(&mut self) {
        while self
            .peek()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$'))
        {
            self.bump();
        }
    }

    /// Consumes one UTF-8 character and returns it.
    fn scan_char(&mut self) -> char {
        let lead = self.peek().unwrap_or(b'?');
        let len = match lead {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        for _ in 0..len {
            self.bump();
        }
        self.bytes
            .get(self.pos.offset - len..self.pos.offset)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|text| text.chars().next())
            .unwrap_or(char::REPLACEMENT_CHARACTER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TokenKind::*;

    fn kinds(src: &str) -> R<Vec<TokenKind>> {
        Ok(tokenize(src)?.iter().map(|token| token.kind).collect())
    }

    type R<T> = Result<T, Box<dyn std::error::Error>>;

    fn texts(src: &str) -> R<Vec<&str>> {
        Ok(tokenize(src)?.iter().map(|token| token.text).collect())
    }

    #[test]
    fn comments_and_escaped_identifiers_are_read() -> R<()> {
        let src = "/* a\n b */ a, \\c d /*x*/ // e\n.f";
        assert_eq!(kinds(src)?, [Ident, Comma, Escaped, Ident, Dot, Ident, Eof]);
        assert_eq!(texts(src)?, ["a", ",", "c", "d", ".", "f", ""]);
        let tokens = tokenize(src)?;
        assert_eq!(tokens[2].span.start.line, 2);
        assert_eq!(tokens[2].span.start.col, 10);
        assert_eq!(text_of(src, tokens[2].span)?, "\\c");
        assert_eq!(text_of(src, tokens[5].span)?, "f");
        Ok(())
    }

    fn text_of(src: &str, span: Span) -> R<&str> {
        src.get(span.start.offset..span.end.offset)
            .ok_or_else(|| "span outside the source".into())
    }

    #[test]
    fn numbers_strings_and_other_characters_are_tokens() -> R<()> {
        let src = "3'b101 x=[4:0] y=1'hFz s=\"a\\\"b\" #é";
        assert_eq!(
            kinds(src)?,
            [
                Number,
                Ident,
                Other('='),
                LBracket,
                Number,
                Colon,
                Number,
                RBracket,
                Ident,
                Other('='),
                Number,
                Ident,
                Other('='),
                String,
                Other('#'),
                Other('é'),
                Eof
            ]
        );
        assert_eq!(
            texts(src)?,
            [
                "3'b101",
                "x",
                "=",
                "[",
                "4",
                ":",
                "0",
                "]",
                "y",
                "=",
                "1'hFz",
                "s",
                "=",
                "\"a\\\"b\"",
                "#",
                "é",
                ""
            ]
        );
        assert_eq!(kinds("4'b0 5'Sd3 6")?, [Number, Number, Number, Eof]);
        Ok(())
    }

    #[test]
    fn the_closing_quote_of_a_string_is_on_its_own() -> R<()> {
        let src = "\"\" x";
        assert_eq!(kinds(src)?, [String, Ident, Eof]);
        assert_eq!(texts(src)?, ["\"\"", "x", ""]);
        Ok(())
    }

    #[test]
    fn unterminated_input_is_an_error_with_a_span() -> R<()> {
        for (src, message, from) in [
            ("a /* open", "unterminated block comment", 2),
            ("a \"open", "unterminated string literal", 2),
            ("a \"line\n\"", "unterminated string literal", 2),
            ("a \\ ", MALFORMED_ESCAPE, 2),
            ("a \\", MALFORMED_ESCAPE, 2),
            ("a \\\n", MALFORMED_ESCAPE, 2),
        ] {
            let error = tokenize(src).err().ok_or("tokenized fine")?;
            assert_eq!(error.message, message, "{src:?}");
            assert_eq!(error.span.start.offset, from, "{src:?}");
        }
        let error = tokenize("a\u{0001}").err().ok_or("tokenized fine")?;
        assert!(error.message.contains("control character"));
        Ok(())
    }
}
