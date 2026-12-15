//! Single-pass lexer for Liberty text.
//!
//! Produces one [`Token`] per word, string or punctuation character and skips
//! what carries no meaning: white space, `/* ... */` and `// ...` comments,
//! and `\` line continuations. A final [`TokenKind::Eof`] token marks the end.
//! The lexer reads bytes and tracks line, column and offset as it goes, so
//! every token knows its span without a second pass.

use super::ast::{Pos, Span};
use super::ParseError;

/// What kind of lexeme a [`Token`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    /// An unquoted word: a name, a number, or a keyword.
    Word,
    /// A double-quoted string, quotes included.
    String,
    LParen,
    RParen,
    LBrace,
    RBrace,
    Colon,
    Semi,
    Comma,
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
/// that does not continue a line, or a control character outside strings and
/// comments.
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
        let kind = match punctuation(byte) {
            Some(kind) => {
                lexer.bump();
                kind
            }
            None => match byte {
                b'"' => {
                    lexer.scan_string()?;
                    TokenKind::String
                }
                b'\\' => return Err(lexer.error(start, STRAY_BACKSLASH)),
                _ if byte.is_ascii_control() => {
                    return Err(
                        lexer.error(start, format!("unexpected control character 0x{byte:02X}"))
                    );
                }
                _ => {
                    lexer.scan_word();
                    TokenKind::Word
                }
            },
        };
        let end = lexer.pos;
        let text = src
            .get(start.offset..end.offset)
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
        b'{' => Some(TokenKind::LBrace),
        b'}' => Some(TokenKind::RBrace),
        b':' => Some(TokenKind::Colon),
        b';' => Some(TokenKind::Semi),
        b',' => Some(TokenKind::Comma),
        _ => None,
    }
}

/// A byte sequence that opens a file and is not part of any token.
const BYTE_ORDER_MARK: &[u8] = &[0xEF, 0xBB, 0xBF];

/// Word delimiters outside a bus range.
const PUNCTUATION: &[u8] = br#"(){}:;,\""#;

const STRAY_BACKSLASH: &str =
    "stray backslash: a backslash outside a string must be followed by a line break";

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

    /// Consumes white space, comments and line continuations.
    fn skip_trivia(&mut self) -> Result<(), ParseError> {
        loop {
            match self.peek() {
                Some(byte) if byte.is_ascii_whitespace() => self.bump(),
                Some(0xEF) if self.pos == Pos::START && self.bytes.starts_with(BYTE_ORDER_MARK) => {
                    self.bump();
                    self.bump();
                    self.bump();
                }
                Some(b'/') if self.peek_ahead(1) == Some(b'*') => self.skip_block_comment()?,
                Some(b'/') if self.peek_ahead(1) == Some(b'/') => self.skip_line_comment(),
                Some(b'\\') => self.skip_continuation()?,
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
        while self.peek().is_some_and(|byte| byte != b'\n') {
            self.bump();
        }
    }

    /// Consumes a `\` that continues the statement on the next line.
    ///
    /// Horizontal white space may follow the backslash, and at the end of the
    /// input nothing needs to follow it at all.
    fn skip_continuation(&mut self) -> Result<(), ParseError> {
        let start = self.pos;
        self.bump();
        while self
            .peek()
            .is_some_and(|byte| byte.is_ascii_whitespace() && byte != b'\n')
        {
            self.bump();
        }
        match self.peek() {
            Some(b'\n') | None => {
                self.bump();
                Ok(())
            }
            Some(_) => Err(self.error(start, STRAY_BACKSLASH)),
        }
    }

    /// Consumes `"..."`.
    ///
    /// A backslash escapes the character after it, so `\"` stays inside the
    /// string and `\` before a line break continues the string on the next
    /// line. A line break that is not escaped means the string was never closed.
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
                    let crlf = self.peek() == Some(b'\r') && self.peek_ahead(1) == Some(b'\n');
                    self.bump();
                    if crlf {
                        self.bump();
                    }
                }
                None | Some(b'\n') => return Err(self.error(start, "unterminated string literal")),
                Some(_) => self.bump(),
            }
        }
    }

    /// Consumes an unquoted word up to the first byte that cannot belong to it.
    fn scan_word(&mut self) {
        while let Some(byte) = self.peek() {
            if !self.continues_word(byte) {
                break;
            }
            self.bump();
            if byte == b'[' {
                self.scan_bus_range_tail();
            }
        }
    }

    /// After `[`, consume `index:index]` if present. Otherwise leave the
    /// cursor after the opening bracket so ordinary word delimiters apply.
    fn scan_bus_range_tail(&mut self) {
        let start = self.pos;
        for &delimiter in b":]" {
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.bump();
            }
            let digits_start = self.pos.offset;
            while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                self.bump();
            }
            if self.pos.offset == digits_start || self.peek() != Some(delimiter) {
                self.pos = start;
                return;
            }
            self.bump();
        }
    }

    /// Whether the byte at the cursor belongs to the word being read.
    fn continues_word(&self, byte: u8) -> bool {
        if byte == b'/' {
            return !matches!(self.peek_ahead(1), Some(b'*' | b'/'));
        }
        !byte.is_ascii_whitespace() && !byte.is_ascii_control() && !PUNCTUATION.contains(&byte)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liberty::test_util::{at, end, TestError, R};
    use TokenKind::*;

    fn token<'a>(tokens: &[Token<'a>], n: usize) -> R<Token<'a>> {
        tokens
            .get(n)
            .copied()
            .ok_or_else(|| TestError::Fail(format!("no token #{n} in {tokens:?}")))
    }

    fn kinds(src: &str) -> R<Vec<TokenKind>> {
        Ok(tokenize(src)?.iter().map(|token| token.kind).collect())
    }

    fn tokenize_err(src: &str) -> R<ParseError> {
        match tokenize(src) {
            Err(error) => Ok(error),
            Ok(tokens) => Err(TestError::Fail(format!(
                "expected an error, got {tokens:?}"
            ))),
        }
    }

    fn assert_words(src: &str, expected: &[&str]) -> R<()> {
        let tokens = tokenize(src)?;
        let words: Vec<&str> = tokens
            .iter()
            .filter(|token| token.kind == Word)
            .map(|token| token.text)
            .collect();
        assert_eq!(words, expected, "{tokens:?}");
        Ok(())
    }

    #[test]
    fn tokens_carry_kind_text_and_span() -> R<()> {
        let src = "library ( x ) {\n  a : \"s\";\n}";
        let tokens = tokenize(src)?;
        let expected = [
            (Word, "library", 0),
            (LParen, "(", 0),
            (Word, "x", 0),
            (RParen, ")", 0),
            (LBrace, "{", 0),
            (Word, "a", 1),
            (Colon, ":", 0),
            (String, "\"s\"", 0),
            (Semi, ";", 0),
            (RBrace, "}", 0),
        ];
        assert_eq!(tokens.len(), expected.len() + 1, "{tokens:?}");
        for (n, (kind, text, occurrence)) in expected.iter().enumerate() {
            let token = token(&tokens, n)?;
            assert_eq!(token.kind, *kind, "{token:?}");
            assert_eq!(token.text, *text, "{token:?}");
            assert_eq!(token.span, at(src, text, *occurrence)?, "{token:?}");
        }
        let eof = token(&tokens, expected.len())?;
        assert_eq!(eof.kind, Eof);
        assert_eq!(eof.text, "");
        assert_eq!(eof.span, end(src));
        Ok(())
    }

    #[test]
    fn comments_are_skipped_and_counted_for_line_numbers() -> R<()> {
        let src = "a /* one\n two */ : 1; // trailing\n// at the end, without a newline";
        let tokens = tokenize(src)?;
        assert_eq!(kinds(src)?, [Word, Colon, Word, Semi, Eof]);
        assert_eq!(token(&tokens, 1)?.span, at(src, ":", 0)?);
        assert_eq!(token(&tokens, 2)?.span, at(src, "1", 0)?);
        assert_eq!(token(&tokens, 2)?.span.start.line, 2);
        assert_eq!(token(&tokens, 4)?.span, end(src));
        Ok(())
    }

    #[test]
    fn comments_inside_a_values_list_are_skipped() -> R<()> {
        let src = "values ( /* a */ \"1\", // b\n \"2\" );";
        let tokens = tokenize(src)?;
        assert_eq!(
            kinds(src)?,
            [Word, LParen, String, Comma, String, RParen, Semi, Eof]
        );
        assert_eq!(token(&tokens, 2)?.span, at(src, "\"1\"", 0)?);
        assert_eq!(token(&tokens, 4)?.span, at(src, "\"2\"", 0)?);
        assert_eq!(token(&tokens, 4)?.span.start.line, 2);
        Ok(())
    }

    #[test]
    fn backslash_continuations_keep_physical_positions() -> R<()> {
        let src = "values ( \\\n \"1\", \\\n \"2\" \\\n );";
        let tokens = tokenize(src)?;
        assert_eq!(
            kinds(src)?,
            [Word, LParen, String, Comma, String, RParen, Semi, Eof]
        );
        assert_eq!(token(&tokens, 2)?.span, at(src, "\"1\"", 0)?);
        assert_eq!(token(&tokens, 4)?.span, at(src, "\"2\"", 0)?);
        assert_eq!(token(&tokens, 4)?.span.start.line, 3);
        assert_eq!(token(&tokens, 5)?.span, at(src, ")", 0)?);
        assert_eq!(token(&tokens, 5)?.span.start.line, 4);
        Ok(())
    }

    #[test]
    fn continuation_accepts_trailing_whitespace_crlf_and_end_of_input() -> R<()> {
        let src = "a \\\t \r\n: 1;\n\\\n";
        let tokens = tokenize(src)?;
        assert_eq!(kinds(src)?, [Word, Colon, Word, Semi, Eof]);
        assert_eq!(token(&tokens, 1)?.span, at(src, ":", 0)?);
        assert_eq!(
            token(&tokens, 1)?.span.start,
            Pos {
                line: 2,
                col: 1,
                offset: 7
            }
        );

        for src in ["a : 1; \\", "a : 1; \\   "] {
            let tokens = tokenize(src)?;
            assert_eq!(kinds(src)?, [Word, Colon, Word, Semi, Eof]);
            assert_eq!(token(&tokens, 4)?.span, end(src));
        }
        Ok(())
    }

    #[test]
    fn backslash_newline_inside_a_string_continues_the_string() -> R<()> {
        let cases = [
            (
                "table : \"L L : - : L ,\\\n         H - : - : N \";",
                "\"L L : - : L ,\\\n         H - : - : N \"",
            ),
            (
                "table : \"L L : - : L ,\\\r\n         H - : - : N \";",
                "\"L L : - : L ,\\\r\n         H - : - : N \"",
            ),
        ];
        for (src, text) in cases {
            let tokens = tokenize(src)?;
            assert_eq!(kinds(src)?, [Word, Colon, String, Semi, Eof], "{src:?}");
            let string = token(&tokens, 2)?;
            assert_eq!(string.text, text);
            assert_eq!(string.span, at(src, text, 0)?);
            assert_eq!(string.span.start.line, 1);
            assert_eq!(string.span.end.line, 2);
            assert_eq!(token(&tokens, 3)?.span, at(src, ";", 0)?);
            assert_eq!(token(&tokens, 3)?.span.start.line, 2);
        }
        Ok(())
    }

    #[test]
    fn escaped_quotes_and_backslashes_stay_inside_the_string() -> R<()> {
        let src = "a : \"say \\\"hi\\\" \\\\ \"; b : 1;";
        let tokens = tokenize(src)?;
        assert_eq!(
            kinds(src)?,
            [Word, Colon, String, Semi, Word, Colon, Word, Semi, Eof]
        );
        let string = token(&tokens, 2)?;
        assert_eq!(string.text, "\"say \\\"hi\\\" \\\\ \"");
        assert_eq!(string.span, at(src, "\"say \\\"hi\\\" \\\\ \"", 0)?);
        assert_eq!(token(&tokens, 3)?.span, at(src, ";", 0)?);
        Ok(())
    }

    #[test]
    fn words_cover_numbers_and_names_with_punctuation() -> R<()> {
        assert_words(
            "x : -1.5e+03; y : A[0]; z : true; w : 1.27008e+06, n : a/b;",
            &[
                "x",
                "-1.5e+03",
                "y",
                "A[0]",
                "z",
                "true",
                "w",
                "1.27008e+06",
                "n",
                "a/b",
            ],
        )
    }

    #[test]
    fn only_complete_bus_ranges_absorb_the_colon() -> R<()> {
        for (src, left, right) in [
            ("A[-4:-1]:0", "A[-4:-1]", "0"),
            ("A[0]:3", "A[0]", "3"),
            ("A[0:3", "A[0", "3"),
        ] {
            assert_eq!(kinds(src)?, [Word, Colon, Word, Eof], "{src}");
            assert_words(src, &[left, right])?;
        }
        Ok(())
    }

    #[test]
    fn a_slash_that_opens_a_comment_ends_a_word() -> R<()> {
        assert_words("a/* c */b// d\nc", &["a", "b", "c"])
    }

    #[test]
    fn columns_count_characters_not_bytes() -> R<()> {
        let src = "a : \"é\";";
        let tokens = tokenize(src)?;
        assert_eq!(token(&tokens, 3)?.span, at(src, ";", 0)?);
        assert_eq!(
            token(&tokens, 3)?.span.start,
            Pos {
                line: 1,
                col: 8,
                offset: 8
            }
        );
        Ok(())
    }

    #[test]
    fn crlf_line_endings_start_a_new_line_at_column_one() -> R<()> {
        let src = "a : 1;\r\nb : 2;";
        let tokens = tokenize(src)?;
        assert_eq!(token(&tokens, 4)?.span, at(src, "b", 0)?);
        assert_eq!(
            token(&tokens, 4)?.span.start,
            Pos {
                line: 2,
                col: 1,
                offset: 8
            }
        );
        Ok(())
    }

    #[test]
    fn a_leading_byte_order_mark_is_skipped() -> R<()> {
        let src = "\u{FEFF}library (x) {}";
        let tokens = tokenize(src)?;
        assert_eq!(
            kinds(src)?,
            [Word, LParen, Word, RParen, LBrace, RBrace, Eof]
        );
        assert_eq!(token(&tokens, 0)?.text, "library");
        assert_eq!(
            token(&tokens, 0)?.span.start,
            Pos {
                line: 1,
                col: 2,
                offset: 3
            }
        );
        Ok(())
    }

    #[test]
    fn an_unterminated_string_is_an_error_at_its_opening_quote() -> R<()> {
        for src in [
            "a : \"oops",
            "a : \"oops\nb : 1;",
            "a : \"oops\\",
            "a : \"oops\\\n",
        ] {
            let error = tokenize_err(src)?;
            assert_eq!(error.span.start, at(src, "\"", 0)?.start, "{src:?}");
            assert!(error.message.contains("unterminated string"), "{error}");
        }
        Ok(())
    }

    #[test]
    fn an_unterminated_block_comment_is_an_error() -> R<()> {
        let src = "a : 1; /* never closed\nstill open";
        let error = tokenize_err(src)?;
        assert_eq!(error.span.start, at(src, "/*", 0)?.start);
        assert_eq!(error.span.end, end(src).end);
        assert!(
            error.message.contains("unterminated block comment"),
            "{error}"
        );
        Ok(())
    }

    #[test]
    fn a_stray_backslash_is_an_error() -> R<()> {
        for src in ["a \\ b : 1;", "a : \\\"x\";"] {
            let error = tokenize_err(src)?;
            assert_eq!(error.span.start, at(src, "\\", 0)?.start, "{src:?}");
            assert!(error.message.contains("stray backslash"), "{error}");
        }
        Ok(())
    }

    #[test]
    fn a_control_character_outside_strings_and_comments_is_an_error() -> R<()> {
        let src = "a /* \u{0001} */ : \"\u{0002}\";";
        assert_eq!(kinds(src)?, [Word, Colon, String, Semi, Eof]);

        let src = "a : \u{0000}1;";
        let error = tokenize_err(src)?;
        assert_eq!(
            error.span.start,
            Pos {
                line: 1,
                col: 5,
                offset: 4
            }
        );
        assert!(error.message.contains("control character"), "{error}");
        Ok(())
    }
}
