//! Lexer for the SDC subset that [`parse`](super::parse) reads.
//!
//! SDC is written in the Tcl language, so the text is split by the rules Tcl
//! has for a command (Tcl language overview, "Basic syntax"): a command is a
//! run of words ended by a line break or a `;`, a `#` opens a comment only
//! where a command may start, and a word is bare, braced `{...}`, quoted
//! `"..."` or the result of a command in `[...]`. A braced word is read
//! literally, braces nesting inside it, which is how a name with brackets is
//! written, as in `{d[2]}`. A backslash before a line break continues the
//! command on the next line.
//!
//! What Tcl would substitute is not read, and is an error rather than a
//! guess: a `$` variable, a `[` inside a query or a quoted word, and a
//! backslash escape. Each `[`, `]` and stray `}` is a token of its own, and
//! the reader finds the query between the brackets. A final
//! [`TokenKind::Eof`] token marks the end.
//!
//! The lexer reads the source through a [`Cursor`], which tracks line, column
//! and offset as it goes, so every token knows its span without a second
//! pass.

use crate::cursor::Cursor;
use crate::liberty::{Pos, Span};

use super::{SdcError, SdcErrorKind};

/// What kind of lexeme a [`Token`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    /// A bare word: a command, a flag, a number or a name.
    Word,
    /// A quoted word `"..."`, without the quotes.
    String,
    /// A braced word `{...}`, without the braces.
    Brace,
    /// `[`, which opens a query.
    LBracket,
    /// `]`, which closes a query.
    RBracket,
    /// A `}` that no braced word opened.
    RBrace,
    /// A line break or `;`, which ends a command.
    End,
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

/// Tcl folds each unescaped backslash-newline and its indentation to one
/// space before parsing words, including inside comments, braces and quotes.
/// Keep the offsets after each fold to map diagnostics to the original file.
pub(super) fn with_logical_lines<T>(
    src: &str,
    read: impl FnOnce(&str) -> Result<T, SdcError>,
) -> Result<T, SdcError> {
    let mut folded = String::new();
    let mut offsets = Vec::new();
    let mut copied_to = 0;
    for (lf, _) in src.match_indices('\n') {
        let before = src[..lf].strip_suffix('\r').unwrap_or(&src[..lf]);
        let slashes = before.bytes().rev().take_while(|&b| b == b'\\').count();
        if slashes % 2 == 0 {
            continue;
        }
        folded.push_str(&src[copied_to..before.len() - 1]);
        folded.push(' ');
        let tail = src[lf + 1..].trim_start_matches([' ', '\t']);
        copied_to = src.len() - tail.len();
        offsets.push((folded.len(), copied_to - folded.len()));
    }
    if offsets.is_empty() {
        return read(src);
    }
    folded.push_str(&src[copied_to..]);
    read(&folded).map_err(|mut error| {
        let mut cursor = Cursor::new(src);
        let mut physical_pos = |offset: usize| {
            let skipped = offsets
                .iter()
                .rev()
                .find(|(at, _)| *at <= offset)
                .map_or(0, |(_, skipped)| *skipped);
            while cursor.pos().offset < offset + skipped {
                cursor.bump();
            }
            cursor.pos()
        };
        error.span = Span::new(
            physical_pos(error.span.start.offset),
            physical_pos(error.span.end.offset),
        );
        error
    })
}

/// Splits logical lines into tokens, ending with a [`TokenKind::Eof`] token. Line
/// breaks that follow one another are one [`TokenKind::End`] token.
///
/// # Errors
///
/// Returns an error for a quoted or braced word that never ends, a `$`, a
/// backslash that continues no line, and a control character outside comments
/// and words.
pub(crate) fn tokenize(src: &str) -> Result<Vec<Token<'_>>, SdcError> {
    let mut cursor = Cursor::new(src);
    let mut tokens: Vec<Token<'_>> = Vec::new();
    // Whether a comment may start where the cursor is: at the start of the
    // text, after a line break or a `;`, and just inside a `[`.
    let mut command_start = true;
    loop {
        while cursor
            .peek()
            .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
        {
            cursor.bump();
        }
        let start = cursor.pos();
        let Some(byte) = cursor.peek() else {
            tokens.push(Token {
                kind: TokenKind::Eof,
                text: "",
                span: Span::at(start),
            });
            return Ok(tokens);
        };
        // The quoting characters a word is wrapped in, one at each end.
        let mut quoted = 0;
        let kind = match byte {
            b'\n' | b';' => {
                cursor.bump();
                if tokens
                    .last()
                    .is_some_and(|token| token.kind == TokenKind::End)
                {
                    continue;
                }
                TokenKind::End
            }
            b'\\' => {
                return Err(SdcError::new(
                    byte_span(&mut cursor),
                    SdcErrorKind::Unsupported {
                        what: "a backslash escape",
                    },
                ));
            }
            b'#' if command_start => {
                while cursor.peek().is_some_and(|byte| byte != b'\n') {
                    cursor.bump();
                }
                continue;
            }
            b'[' => {
                cursor.bump();
                TokenKind::LBracket
            }
            b']' => {
                cursor.bump();
                TokenKind::RBracket
            }
            b'}' => {
                cursor.bump();
                TokenKind::RBrace
            }
            b'{' => {
                scan_brace(&mut cursor)?;
                quoted = 1;
                TokenKind::Brace
            }
            b'"' => {
                scan_quoted(&mut cursor)?;
                quoted = 1;
                TokenKind::String
            }
            b'$' => {
                return Err(SdcError::new(
                    byte_span(&mut cursor),
                    SdcErrorKind::Unsupported {
                        what: "variable substitution with `$`",
                    },
                ));
            }
            byte if byte.is_ascii_control() => {
                return Err(SdcError::new(
                    byte_span(&mut cursor),
                    SdcErrorKind::Unexpected {
                        expected: "printable text".to_owned(),
                        found: format!("control character 0x{byte:02X}"),
                    },
                ));
            }
            _ => {
                scan_word(&mut cursor);
                TokenKind::Word
            }
        };
        command_start = matches!(kind, TokenKind::End | TokenKind::LBracket);
        let end = cursor.pos();
        let text = src
            .get(start.offset + quoted..end.offset - quoted)
            .ok_or_else(|| {
                SdcError::new(
                    Span::new(start, end),
                    SdcErrorKind::Unexpected {
                        expected: "a word that ends on a character boundary".to_owned(),
                        found: "a character cut in two".to_owned(),
                    },
                )
            })?;
        tokens.push(Token {
            kind,
            text,
            span: Span::new(start, end),
        });
    }
}

/// Consumes `{...}`, braces nesting inside it. A backslash quotes nothing
/// here: the word is read literally.
fn scan_brace(cursor: &mut Cursor<'_>) -> Result<(), SdcError> {
    let start = cursor.pos();
    cursor.bump();
    let mut depth = 1usize;
    loop {
        match cursor.peek() {
            None => {
                return Err(SdcError::new(
                    Span::new(start, cursor.pos()),
                    SdcErrorKind::Unterminated {
                        what: "braced word",
                    },
                ));
            }
            Some(b'{') => depth += 1,
            Some(b'}') => {
                depth -= 1;
                if depth == 0 {
                    cursor.bump();
                    return Ok(());
                }
            }
            Some(_) => {}
        }
        cursor.bump();
    }
}

/// Consumes `"..."`, literally. A line break inside is part of the word.
fn scan_quoted(cursor: &mut Cursor<'_>) -> Result<(), SdcError> {
    let start = cursor.pos();
    cursor.bump();
    loop {
        match cursor.peek() {
            Some(b'"') => {
                cursor.bump();
                return Ok(());
            }
            Some(b'\\') => {
                return Err(SdcError::new(
                    byte_span(cursor),
                    SdcErrorKind::Unsupported {
                        what: "a backslash escape",
                    },
                ));
            }
            Some(b'$') => {
                return Err(SdcError::new(
                    byte_span(cursor),
                    SdcErrorKind::Unsupported {
                        what: "variable substitution with `$`",
                    },
                ));
            }
            Some(b'[') => {
                return Err(SdcError::new(
                    byte_span(cursor),
                    SdcErrorKind::Unsupported {
                        what: "a query inside a quoted word",
                    },
                ));
            }
            None => {
                return Err(SdcError::new(
                    Span::new(start, cursor.pos()),
                    SdcErrorKind::Unterminated {
                        what: "quoted word",
                    },
                ));
            }
            Some(_) => cursor.bump(),
        }
    }
}

/// Consumes a bare word up to the white space or the character that ends it.
fn scan_word(cursor: &mut Cursor<'_>) {
    while cursor.peek().is_some_and(|byte| !ends_word(byte)) {
        cursor.bump();
    }
}

/// The span of the byte at the cursor, which is consumed.
fn byte_span(cursor: &mut Cursor<'_>) -> Span {
    let start = cursor.pos();
    cursor.bump();
    Span::new(start, cursor.pos())
}

/// Whether `byte` ends a bare word.
fn ends_word(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || byte.is_ascii_control()
        || matches!(byte, b';' | b'[' | b']' | b'{' | b'}' | b'"' | b'\\' | b'$')
}

#[cfg(test)]
mod tests {
    use super::*;
    use TokenKind::*;

    type R<T> = Result<T, Box<dyn std::error::Error>>;

    fn tokens(src: &str) -> R<Vec<Token<'_>>> {
        Ok(tokenize(src)?)
    }

    fn kinds(src: &str) -> R<Vec<TokenKind>> {
        Ok(with_logical_lines(src, |src| {
            Ok(tokenize(src)?.iter().map(|token| token.kind).collect())
        })?)
    }

    fn texts(src: &str) -> R<Vec<&str>> {
        Ok(tokens(src)?.iter().map(|token| token.text).collect())
    }

    #[test]
    fn words_quotes_braces_and_queries_are_tokens() -> R<()> {
        let src = "set_load -pin_load 1.5 [get_ports \"a b\"] {d[2]} x#y";
        assert_eq!(
            kinds(src)?,
            [Word, Word, Word, LBracket, Word, String, RBracket, Brace, Word, Eof]
        );
        assert_eq!(
            texts(src)?,
            [
                "set_load",
                "-pin_load",
                "1.5",
                "[",
                "get_ports",
                "a b",
                "]",
                "d[2]",
                "x#y",
                ""
            ]
        );
        // A quoted word spans its quotes and holds what is between them.
        let quoted = tokens(src)?[5];
        let start = src.find("\"a b\"").ok_or("the quoted word")?;
        assert_eq!(
            (quoted.span.start.offset, quoted.span.end.offset),
            (start, start + 5)
        );
        assert_eq!(
            (quoted.span.start.line, quoted.span.start.col),
            (1, start + 1)
        );
        // Braces nest inside a braced word, and a word may be empty.
        assert_eq!(texts("{a {b} c} \"\" {}")?, ["a {b} c", "", "", ""]);
        assert_eq!(kinds("{a {b} c} \"\" {}")?, [Brace, String, Brace, Eof]);
        Ok(())
    }

    #[test]
    fn line_breaks_end_commands_and_are_counted() -> R<()> {
        let src = "a\n  b\r\n\tc\n\n\n;";
        assert_eq!(kinds(src)?, [Word, End, Word, End, Word, End, Eof]);
        let b = tokens(src)?[2];
        assert_eq!((b.span.start.line, b.span.start.col), (2, 3));
        let c = tokens(src)?[4];
        assert_eq!((c.span.start.line, c.span.start.col), (3, 2));
        // A backslash before a line break continues the command.
        assert_eq!(kinds("a \\\n  b")?, [Word, Word, Eof]);
        assert_eq!(kinds("a \\\r\n\r\n  b")?, [Word, End, Word, Eof]);
        Ok(())
    }

    #[test]
    fn comments_open_only_where_a_command_starts() -> R<()> {
        let src = "# head\n;set_load 4 [get_nets n1]; # tail\nset_load 5 # word\n[ # inside\n get_nets n1 ]";
        assert_eq!(
            kinds(src)?,
            [
                End, Word, Word, LBracket, Word, Word, RBracket, End, Word, Word, Word, Word, End,
                LBracket, End, Word, Word, RBracket, Eof
            ]
        );
        assert_eq!(
            texts(src)?[8..12],
            ["set_load", "5", "#", "word"],
            "a `#` inside a command is a word"
        );
        Ok(())
    }

    #[test]
    fn unterminated_words_are_errors_from_their_opening() -> R<()> {
        for (src, what, opening) in [
            ("a {b", "braced word", 2),
            ("a {b {c}", "braced word", 2),
            ("a \"b", "quoted word", 2),
            ("a \"b\n", "quoted word", 2),
        ] {
            let error = tokenize(src).err().ok_or("tokenized fine")?;
            assert_eq!(error.kind, SdcErrorKind::Unterminated { what }, "{src:?}");
            assert_eq!(
                (error.span.start.offset, error.span.end.offset),
                (opening, src.len()),
                "{src:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn what_tcl_substitutes_is_refused() -> R<()> {
        for (src, what, at) in [
            ("a $b", "variable substitution with `$`", 2),
            ("a\\ b", "a backslash escape", 1),
            ("a\"$b\"", "variable substitution with `$`", 2),
            ("a\"[b]\"", "a query inside a quoted word", 2),
            ("a\"\\\"b\"", "a backslash escape", 2),
        ] {
            let error = tokenize(src).err().ok_or("tokenized fine")?;
            assert_eq!(error.kind, SdcErrorKind::Unsupported { what }, "{src:?}");
            assert_eq!(
                (error.span.start.offset, error.span.end.offset),
                (at, at + 1),
                "{src:?}"
            );
        }
        let error = tokenize("a\u{1}").err().ok_or("tokenized fine")?;
        assert_eq!(
            error.kind,
            SdcErrorKind::Unexpected {
                expected: "printable text".to_owned(),
                found: "control character 0x01".to_owned(),
            }
        );
        Ok(())
    }
}
