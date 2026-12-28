//! Liberty (`.lib`) front end: a tokenizer, a lossless group AST and the
//! typed library model read from it.
//!
//! [`parse`] turns the text of a Liberty file into a [`File`] of statements
//! that keep their order and their exact source text, each with a span. The
//! format is the published Liberty file syntax (Liberty User Guide and Liberty
//! Reference Manual, file-syntax chapter): `/* ... */` and `// ...` comments,
//! `\` line continuations, `"..."` strings, and three statement forms — a
//! group, a simple attribute and a complex attribute.
//!
//! Nothing is interpreted beyond that: numbers, units and escape sequences
//! stay as written, and every node has a span. [`Library::from_ast`] is the
//! stage that converts them. It reads the units, the slew thresholds, timing
//! and power templates, cells, pins with their [`Expr`] functions, timing
//! arcs, power groups and the `ff` and `latch` groups of the file's `library`
//! group into a
//! [`Library`] whose numbers are in picoseconds, femtofarads, watts and
//! femtojoules, and it reports what it cannot read as a [`LibertyError`] at
//! the span of the statement at fault. A function or a sequential group's
//! expression is parsed by the grammar of [`Expr`], and every name it uses
//! must be a pin of its cell, a member of one of its `bus` or `bundle`
//! groups, or a state variable of one of its `ff` or `latch` groups.

mod ast;
mod expr;
mod lexer;
mod model;
pub(crate) mod units;

use std::fmt;

use lexer::{Token, TokenKind};

pub use ast::{Attr, ComplexAttr, File, Group, Item, Pos, Span, Value, ValueKind};
pub use expr::{Expr, MAX_NESTING};
pub use model::{
    Cell, ClearPreset, DelayThresholds, Direction, FlipFlop, InternalPower, Latch, LeakagePower,
    LibertyError, Library, MinPulseWidth, MinimumPeriod, PgPin, Pin, PowerTable, SlewThresholds,
    Table, TableTemplate, TimingArc, TimingSense, TimingType, Variable,
};
pub use units::{Quantity, Scale, Units};

/// The most groups that may be nested inside one another; any deeper is a
/// parse error, so hostile input cannot exhaust the stack.
pub const MAX_DEPTH: usize = 128;

/// Why a Liberty file could not be parsed, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// What went wrong, in terms of what was expected and what was found.
    pub message: String,
    /// The offending token, or the point where the input ended.
    pub span: Span,
}

impl ParseError {
    pub(crate) fn new(span: Span, message: impl Into<String>) -> Self {
        ParseError {
            message: message.into(),
            span,
        }
    }

    /// An error saying that `what` was expected where `found` is.
    fn expected(what: &str, found: Token<'_>) -> Self {
        Self::new(
            found.span,
            format!("expected {what}, found {}", describe(found)),
        )
    }
}

impl fmt::Display for ParseError {
    /// `line:column: message`, in the manner of a compiler diagnostic.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}: {}",
            self.span.start.line, self.span.start.col, self.message
        )
    }
}

impl std::error::Error for ParseError {}

/// Parses a Liberty file into a lossless tree.
///
/// # Errors
///
/// Returns a [`ParseError`] carrying the span of the offending token when the
/// input is not well-formed Liberty: an unterminated string, comment or group,
/// a missing `;`, a stray `}`, an empty file, or nesting deeper than
/// [`MAX_DEPTH`]. The input is never panicked on.
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse, Item, ValueKind};
///
/// let src = "library (demo) {\n  time_unit : \"1ns\";\n  capacitive_load_unit ( 1.0, pf );\n}\n";
///
/// let file = parse(src)?;
/// assert!(matches!(
///     &file.items[..],
///     [Item::Group(library)]
///         if library.name == "library"
///             && matches!(
///                 &library.items[..],
///                 [Item::Attr(unit), Item::ComplexAttr(load)]
///                     if unit.value.kind == ValueKind::String
///                         && unit.value.text == "\"1ns\""
///                         && load.values[1].text == "pf"
///             )
/// ));
///
/// let broken = "library (demo) { time_unit : \"1ns\" }";
/// assert!(parse(broken).is_err());
/// # Ok::<(), chronos::liberty::ParseError>(())
/// ```
pub fn parse(src: &str) -> Result<File<'_>, ParseError> {
    Parser {
        tokens: lexer::tokenize(src)?,
        next: 0,
    }
    .parse_file()
}

/// The whole token stream of a file, with the token to read next.
struct Parser<'a> {
    tokens: Vec<Token<'a>>,
    next: usize,
}

impl<'a> Parser<'a> {
    /// The token to read next, which is the end of input once all others were read.
    fn peek(&self) -> Token<'a> {
        self.tokens.get(self.next).copied().unwrap_or(Token::END)
    }

    /// Reads the next token, or the end of input again if it was already reached.
    fn bump(&mut self) -> Token<'a> {
        let token = self.peek();
        if token.kind != TokenKind::Eof {
            self.next += 1;
        }
        token
    }

    /// Whether every token has been read.
    fn at_end(&self) -> bool {
        self.peek().kind == TokenKind::Eof
    }

    /// Reads the next token, which must be of `kind`; otherwise reports it in place of `what`.
    fn require(&mut self, kind: TokenKind, what: &str) -> Result<Token<'a>, ParseError> {
        let token = self.peek();
        if token.kind == kind {
            Ok(self.bump())
        } else {
            Err(ParseError::expected(what, token))
        }
    }

    fn parse_file(&mut self) -> Result<File<'a>, ParseError> {
        let mut items = Vec::new();
        while !self.at_end() {
            items.push(self.parse_statement(0)?);
        }
        let end = self.peek();
        if items.is_empty() {
            return Err(ParseError::expected("at least one group or attribute", end));
        }
        Ok(File {
            items,
            span: Span::new(Pos::START, end.span.end),
        })
    }

    /// Reads one statement — a group or an attribute — that sits `depth` group
    /// levels below the top of the file.
    fn parse_statement(&mut self, depth: usize) -> Result<Item<'a>, ParseError> {
        let name = self.require(TokenKind::Word, "a group or attribute name")?;
        match self.peek().kind {
            TokenKind::Colon => self.parse_attr(name).map(Item::Attr),
            TokenKind::LParen => self.parse_parenthesized(name, depth),
            _ => Err(ParseError::expected(
                &format!("':' or '(' after '{}'", name.text),
                self.peek(),
            )),
        }
    }

    /// Reads a simple attribute, `name : value ;`, once its name is read.
    fn parse_attr(&mut self, name: Token<'a>) -> Result<Attr<'a>, ParseError> {
        self.bump();
        let value = self.parse_value()?;
        let after = self.peek();
        if after.kind != TokenKind::Semi {
            return Err(ParseError::expected(
                &format!("';' after the value of attribute '{}'", name.text),
                after,
            ));
        }
        let semi = self.bump();
        Ok(Attr {
            name: name.text,
            name_span: name.span,
            value,
            span: Span::new(name.span.start, semi.span.end),
        })
    }

    /// Reads what follows a statement's name and its `(`: the values, the `)`,
    /// and then either the `;` of a complex attribute or the body of a group.
    fn parse_parenthesized(
        &mut self,
        name: Token<'a>,
        depth: usize,
    ) -> Result<Item<'a>, ParseError> {
        self.bump();
        let values = self.parse_values()?;
        self.require(TokenKind::RParen, "')'")?;
        match self.peek().kind {
            TokenKind::Semi => {
                let semi = self.bump();
                Ok(Item::ComplexAttr(ComplexAttr {
                    name: name.text,
                    name_span: name.span,
                    values,
                    span: Span::new(name.span.start, semi.span.end),
                }))
            }
            TokenKind::LBrace => self.parse_group(name, values, depth).map(Item::Group),
            _ => Err(ParseError::expected(
                &format!("';' or '{{' after the ')' of '{}'", name.text),
                self.peek(),
            )),
        }
    }

    /// Reads the body of a group, `name ( ... ) { ... }`, once its `(` and `)` are read.
    fn parse_group(
        &mut self,
        name: Token<'a>,
        args: Vec<Value<'a>>,
        depth: usize,
    ) -> Result<Group<'a>, ParseError> {
        let brace = self.bump();
        if depth >= MAX_DEPTH {
            return Err(ParseError::new(
                brace.span,
                format!("groups may not be nested deeper than {MAX_DEPTH} levels"),
            ));
        }
        let mut items = Vec::new();
        while !self.at_end() && self.peek().kind != TokenKind::RBrace {
            items.push(self.parse_statement(depth + 1)?);
        }
        let close = self.peek();
        if close.kind != TokenKind::RBrace {
            return Err(ParseError::new(
                close.span,
                format!(
                    "unclosed group '{}' (opened at {}): expected '}}', found {}",
                    name.text,
                    name.span.start,
                    describe(close)
                ),
            ));
        }
        self.bump();
        Ok(Group {
            name: name.text,
            name_span: name.span,
            args,
            items,
            span: Span::new(name.span.start, close.span.end),
        })
    }

    /// Reads one value: an unquoted word or a quoted string.
    fn parse_value(&mut self) -> Result<Value<'a>, ParseError> {
        let token = self.peek();
        let kind = match token.kind {
            TokenKind::Word => ValueKind::Word,
            TokenKind::String => ValueKind::String,
            _ => return Err(ParseError::expected("a value", token)),
        };
        self.bump();
        Ok(Value {
            kind,
            text: token.text,
            span: token.span,
        })
    }

    /// Reads comma-separated values up to the `)`, which is left unread. The list may be empty.
    fn parse_values(&mut self) -> Result<Vec<Value<'a>>, ParseError> {
        let mut values = Vec::new();
        if self.peek().kind == TokenKind::RParen {
            return Ok(values);
        }
        loop {
            values.push(self.parse_value()?);
            let token = self.peek();
            if token.kind == TokenKind::Comma {
                self.bump();
            } else if token.kind == TokenKind::RParen {
                return Ok(values);
            } else {
                return Err(ParseError::expected("',' or ')' after a value", token));
            }
        }
    }
}

/// The most characters of a token shown in an error message before it is cut off.
const SHOWN: usize = 40;

/// How a token is named in an error message.
fn describe(token: Token<'_>) -> String {
    match token.kind {
        TokenKind::Eof => "end of input".to_owned(),
        TokenKind::Word | TokenKind::String => {
            let mut shown: String = token.text.chars().take(SHOWN).collect();
            if token.text.chars().nth(SHOWN).is_some() {
                shown.push_str("...");
            }
            format!("'{}'", shown.replace('\n', "\\n"))
        }
        TokenKind::LParen => "'('".to_owned(),
        TokenKind::RParen => "')'".to_owned(),
        TokenKind::LBrace => "'{'".to_owned(),
        TokenKind::RBrace => "'}'".to_owned(),
        TokenKind::Colon => "':'".to_owned(),
        TokenKind::Semi => "';'".to_owned(),
        TokenKind::Comma => "','".to_owned(),
    }
}

#[cfg(test)]
pub(crate) mod test_util {
    use super::ParseError;
    use crate::liberty::ast::{Pos, Span};

    /// Why a test gave up: an unexpected parse error, or input that lacks what the test looks for.
    #[derive(Debug)]
    pub(crate) enum TestError {
        Parse(ParseError),
        Fail(String),
    }

    impl From<ParseError> for TestError {
        fn from(error: ParseError) -> Self {
            TestError::Parse(error)
        }
    }

    impl std::fmt::Display for TestError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                TestError::Parse(error) => write!(f, "{error}"),
                TestError::Fail(message) => write!(f, "{message}"),
            }
        }
    }

    pub(crate) type R<T> = Result<T, TestError>;

    /// The `n`th (0-based) occurrence of `needle` in `src`, located by counting
    /// newlines and characters — independently of the lexer under test.
    pub(crate) fn at(src: &str, needle: &str, n: usize) -> R<Span> {
        let Some(start) = src.match_indices(needle).map(|(offset, _)| offset).nth(n) else {
            return Err(TestError::Fail(format!("no occurrence #{n} of {needle:?}")));
        };
        Ok(Span::new(
            pos_at(src, start),
            pos_at(src, start + needle.len()),
        ))
    }

    /// The empty span just past the last character of `src`.
    pub(crate) fn end(src: &str) -> Span {
        Span::at(pos_at(src, src.len()))
    }

    /// The source a span covers, as an offset range for comparisons.
    pub(crate) fn text_of(src: &str, span: Span) -> R<&str> {
        src.get(span.start.offset..span.end.offset)
            .ok_or_else(|| TestError::Fail(format!("span {span:?} is outside the source")))
    }

    fn pos_at(src: &str, offset: usize) -> Pos {
        let before = &src[..offset];
        let line = before.matches('\n').count() + 1;
        let last_line = before.rsplit_once('\n').map_or(before, |(_, last)| last);
        Pos {
            line,
            col: last_line.chars().count() + 1,
            offset,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liberty::test_util::{at, end, text_of, TestError, R};
    use ValueKind::{String, Word};

    fn parse_err(src: &str) -> R<ParseError> {
        match parse(src) {
            Err(error) => Ok(error),
            Ok(file) => Err(TestError::Fail(format!(
                "expected an error, parsed {file:?}"
            ))),
        }
    }

    /// The one top-level group of a file written for the test.
    fn one_group(src: &str) -> R<Group<'_>> {
        let file = parse(src)?;
        match file.items.as_slice() {
            [Item::Group(group)] => Ok(group.clone()),
            items => Err(TestError::Fail(format!(
                "expected one top-level group, got {items:?}"
            ))),
        }
    }

    fn as_attr<'a>(item: Option<&'a Item<'a>>) -> R<&'a Attr<'a>> {
        match item {
            Some(Item::Attr(attr)) => Ok(attr),
            other => Err(TestError::Fail(format!(
                "expected a simple attribute, got {other:?}"
            ))),
        }
    }

    fn as_complex_attr<'a>(item: Option<&'a Item<'a>>) -> R<&'a ComplexAttr<'a>> {
        match item {
            Some(Item::ComplexAttr(attr)) => Ok(attr),
            other => Err(TestError::Fail(format!(
                "expected a complex attribute, got {other:?}"
            ))),
        }
    }

    fn as_group<'a>(item: Option<&'a Item<'a>>) -> R<&'a Group<'a>> {
        match item {
            Some(Item::Group(group)) => Ok(group),
            other => Err(TestError::Fail(format!("expected a group, got {other:?}"))),
        }
    }

    fn texts<'a>(values: &'a [Value<'a>]) -> Vec<(ValueKind, &'a str)> {
        values
            .iter()
            .map(|value| (value.kind, value.text))
            .collect()
    }

    fn pair<T>(items: &[T]) -> R<(&T, &T)> {
        match items {
            [first, second] => Ok((first, second)),
            _ => Err(TestError::Fail(format!(
                "expected two items, got {}",
                items.len()
            ))),
        }
    }

    #[test]
    fn a_group_keeps_arguments_and_items_in_source_order() -> R<()> {
        let src =
            "library ( \"demo\", v2 ) { area : 1; values ( \"x\", y ); cell (c) { } b : 2.5; }";
        let library = one_group(src)?;
        assert_eq!(library.name, "library");
        assert_eq!(library.name_span, at(src, "library", 0)?);
        assert_eq!(texts(&library.args), [(String, "\"demo\""), (Word, "v2")]);
        assert_eq!(library.span, at(src, src, 0)?);

        let items = library.items.as_slice();
        let area = as_attr(items.first())?;
        assert_eq!(
            (area.name, area.value.kind, area.value.text),
            ("area", Word, "1")
        );
        let values = as_complex_attr(items.get(1))?;
        assert_eq!(values.name, "values");
        assert_eq!(texts(&values.values), [(String, "\"x\""), (Word, "y")]);
        let cell = as_group(items.get(2))?;
        assert_eq!(cell.name, "cell");
        assert_eq!(texts(&cell.args), [(Word, "c")]);
        assert_eq!(cell.items.len(), 0);
        let b = as_attr(items.get(3))?;
        assert_eq!((b.name, b.value.text), ("b", "2.5"));
        Ok(())
    }

    #[test]
    fn unquoted_bus_ranges_keep_their_text_and_span() -> R<()> {
        let src = "bus(A) { pin(A[0:3],A[15:4]) { capacitance:4; } }";
        let bus = one_group(src)?;
        let pin = as_group(bus.items.first())?;
        assert_eq!(texts(&pin.args), [(Word, "A[0:3]"), (Word, "A[15:4]")]);
        for arg in &pin.args {
            assert_eq!(arg.span, at(src, arg.text, 0)?);
            assert_eq!(text_of(src, arg.span)?, arg.text);
        }
        let cap = as_attr(pin.items.first())?;
        assert_eq!((cap.name, cap.value.text), ("capacitance", "4"));
        Ok(())
    }

    #[test]
    fn spans_run_from_the_name_to_the_terminator() -> R<()> {
        let src = "library (x) {\n  area : 1;\n  values ( 2, \"3\" );\n  gate () { }\n}";
        let library = one_group(src)?;
        assert_eq!(
            library.span,
            Span::new(at(src, "library", 0)?.start, at(src, "}", 1)?.end)
        );

        let items = library.items.as_slice();
        let area = as_attr(items.first())?;
        assert_eq!(area.span, at(src, "area : 1;", 0)?);
        assert_eq!(area.name_span, at(src, "area", 0)?);
        assert_eq!(
            area.value.span,
            Span::new(at(src, "1", 0)?.start, at(src, ";", 0)?.start)
        );
        assert_eq!(text_of(src, area.span)?, "area : 1;");

        let values = as_complex_attr(items.get(1))?;
        assert_eq!(values.span, at(src, "values ( 2, \"3\" );", 0)?);
        assert_eq!(values.name_span, at(src, "values", 0)?);
        let (two, three) = pair(&values.values)?;
        assert_eq!(two.span, at(src, "2", 0)?);
        assert_eq!(three.span, at(src, "\"3\"", 0)?);

        let gate = as_group(items.get(2))?;
        assert_eq!(gate.span, at(src, "gate () { }", 0)?);
        assert_eq!(gate.name_span, at(src, "gate", 0)?);
        assert!(gate.args.is_empty() && gate.items.is_empty());
        Ok(())
    }

    #[test]
    fn a_name_followed_by_a_brace_is_a_group_and_by_a_semicolon_a_complex_attribute() -> R<()> {
        let src = "library (x) { pin ( A ) { } pin ( B ) ; }";
        let library = one_group(src)?;
        let items = library.items.as_slice();
        assert_eq!(as_group(items.first())?.name, "pin");
        let pin = as_complex_attr(items.get(1))?;
        assert_eq!((pin.name, pin.values.len()), ("pin", 1));
        assert_eq!(texts(&pin.values), [(Word, "B")]);
        assert_eq!(pin.span, at(src, "pin ( B ) ;", 0)?);
        assert_eq!(items.len(), 2);
        Ok(())
    }

    #[test]
    fn a_file_keeps_every_top_level_statement() -> R<()> {
        let src = "/* header */\ndefine ( a, b, string ) ;\nlibrary (x) { }\n";
        let file = parse(src)?;
        let items = file.items.as_slice();
        let define = as_complex_attr(items.first())?;
        assert_eq!(
            texts(&define.values).as_slice(),
            [(Word, "a"), (Word, "b"), (Word, "string")]
        );
        assert_eq!(define.span, at(src, "define ( a, b, string ) ;", 0)?);
        assert_eq!(as_group(items.get(1))?.name, "library");
        assert_eq!(items.len(), 2);
        assert_eq!(file.span, Span::new(Pos::START, end(src).end));
        Ok(())
    }

    #[test]
    fn values_round_trip_as_exact_source_text() -> R<()> {
        let src = "library ( \"demo\" ) { area : \"1ns\"; values ( -1.5e+03, \"s, t\" ); }";
        let library = one_group(src)?;
        let items = library.items.as_slice();
        let area = as_attr(items.first())?;
        assert_eq!(
            (area.value.kind, area.value.text, area.value.unquoted()),
            (String, "\"1ns\"", "1ns")
        );
        assert_eq!(text_of(src, area.value.span)?, "\"1ns\"");
        let values = as_complex_attr(items.get(1))?;
        let (number, list) = pair(&values.values)?;
        assert_eq!(
            (number.kind, number.text, number.unquoted()),
            (Word, "-1.5e+03", "-1.5e+03")
        );
        assert_eq!(
            (list.kind, list.text, list.unquoted()),
            (String, "\"s, t\"", "s, t")
        );
        for value in library.args.iter().chain(&values.values) {
            assert_eq!(text_of(src, value.span)?, value.text);
        }
        Ok(())
    }

    #[test]
    fn empty_input_is_an_error_at_its_end() -> R<()> {
        for src in [
            "",
            "   \n\t",
            "/* only a comment */\n// and another",
            "\u{FEFF}",
        ] {
            let error = parse_err(src)?;
            assert_eq!(error.span, end(src), "{src:?}");
            assert!(
                error
                    .message
                    .contains("expected at least one group or attribute"),
                "{error}"
            );
        }
        assert_eq!(parse_err("")?.span.start, Pos::START);
        Ok(())
    }

    #[test]
    fn an_unterminated_string_is_a_span_annotated_error() -> R<()> {
        let src = "library (x) {\n  area : \"oops\n}";
        let error = parse_err(src)?;
        assert_eq!(error.span.start, at(src, "\"", 0)?.start);
        assert_eq!(error.span.start.line, 2);
        assert!(error.message.contains("unterminated string"), "{error}");
        assert_eq!(
            error.to_string(),
            format!("{}: {}", at(src, "\"", 0)?.start, error.message)
        );
        Ok(())
    }

    #[test]
    fn an_unterminated_comment_is_a_span_annotated_error() -> R<()> {
        let src = "library (x) {\n  /* open";
        let error = parse_err(src)?;
        assert_eq!(error.span, Span::new(at(src, "/*", 0)?.start, end(src).end));
        assert!(
            error.message.contains("unterminated block comment"),
            "{error}"
        );
        Ok(())
    }

    #[test]
    fn an_unterminated_group_is_reported_at_the_end_of_input() -> R<()> {
        let src = "library (x) {\n  cell (c) {\n    area : 1;";
        let error = parse_err(src)?;
        assert_eq!(error.span, end(src));
        assert!(error.message.contains("unclosed group 'cell'"), "{error}");
        assert!(error.message.contains("opened at 2:3"), "{error}");
        assert!(error.message.contains("end of input"), "{error}");
        Ok(())
    }

    #[test]
    fn a_missing_semicolon_is_reported_at_the_next_token() -> R<()> {
        let src = "library (x) {\n  area : 3.75\n  cell (c) { }\n}";
        let error = parse_err(src)?;
        assert_eq!(error.span, at(src, "cell", 0)?);
        assert!(
            error
                .message
                .contains("expected ';' after the value of attribute 'area'"),
            "{error}"
        );
        assert!(error.message.contains("found 'cell'"), "{error}");

        let src = "library (x) { area : 3.75 }";
        let error = parse_err(src)?;
        assert_eq!(error.span, at(src, "}", 0)?);
        assert!(
            error
                .message
                .contains("expected ';' after the value of attribute 'area'"),
            "{error}"
        );

        let src = "library (x) { values ( \"1\" ) }";
        let error = parse_err(src)?;
        assert_eq!(error.span, at(src, "}", 0)?);
        assert!(
            error
                .message
                .contains("expected ';' or '{' after the ')' of 'values'"),
            "{error}"
        );
        Ok(())
    }

    #[test]
    fn a_stray_closing_brace_is_reported_at_the_brace() -> R<()> {
        let src = "library (x) { }\n}";
        let error = parse_err(src)?;
        assert_eq!(error.span, at(src, "}", 1)?);
        assert_eq!(
            error.message,
            "expected a group or attribute name, found '}'"
        );
        Ok(())
    }

    #[test]
    fn malformed_statements_are_reported_at_the_offending_token() -> R<()> {
        let cases = [
            (
                "library (x) { area ; }",
                ";",
                0,
                "expected ':' or '(' after 'area', found ';'",
            ),
            (
                "library (x) { area : ; }",
                ";",
                0,
                "expected a value, found ';'",
            ),
            (
                "library (x) { area : 1 2; }",
                "2",
                0,
                "expected ';' after the value of attribute 'area', found '2'",
            ),
            (
                "library (x) { (x) { } }",
                "(",
                1,
                "expected a group or attribute name, found '('",
            ),
            (
                "library (x) { values ( 1, ) ; }",
                ")",
                1,
                "expected a value, found ')'",
            ),
            (
                "library (x) { values ( 1 2 ) ; }",
                "2",
                0,
                "expected ',' or ')' after a value, found '2'",
            ),
            (
                "library (x) { values ) ; }",
                ")",
                1,
                "expected ':' or '(' after 'values', found ')'",
            ),
            (
                "library (x) { values ( 1 ) { } ; }",
                ";",
                0,
                "expected a group or attribute name, found ';'",
            ),
            (
                "library (x) { \"area\" : 1; }",
                "\"area\"",
                0,
                "expected a group or attribute name, found '\"area\"'",
            ),
        ];
        for (src, needle, n, message) in cases {
            let error = parse_err(src)?;
            assert_eq!(error.span.start, at(src, needle, n)?.start, "{src:?}");
            assert_eq!(error.message, message, "{src:?}");
        }

        let cases = [
            (
                "library",
                "expected ':' or '(' after 'library', found end of input",
            ),
            (
                "library (x) { area :",
                "expected a value, found end of input",
            ),
            (
                "library (x) { values (",
                "expected a value, found end of input",
            ),
            (
                "library (x) { values ( \"1\"",
                "expected ',' or ')' after a value, found end of input",
            ),
            (
                "library (x)",
                "expected ';' or '{' after the ')' of 'library', found end of input",
            ),
            (
                "library (x) {",
                "unclosed group 'library' (opened at 1:1): expected '}', found end of input",
            ),
        ];
        for (src, message) in cases {
            let error = parse_err(src)?;
            assert_eq!(error.span, end(src), "{src:?}");
            assert_eq!(error.message, message, "{src:?}");
        }
        Ok(())
    }

    #[test]
    fn nesting_is_bounded() -> R<()> {
        let nested = |depth: usize| {
            let src = format!("{}{}", "g () { ".repeat(depth), "}".repeat(depth));
            parse(&src).map(|file| {
                let mut group = match file.items.as_slice() {
                    [Item::Group(group)] => group,
                    _ => return usize::MAX,
                };
                let mut levels = 1;
                while let [Item::Group(inner)] = group.items.as_slice() {
                    group = inner;
                    levels += 1;
                }
                levels
            })
        };
        assert_eq!(nested(MAX_DEPTH)?, MAX_DEPTH);

        let error = nested(MAX_DEPTH + 1).err().ok_or_else(|| {
            TestError::Fail(format!("nesting deeper than {MAX_DEPTH} was accepted"))
        })?;
        assert_eq!(
            error.span.start,
            Pos {
                line: 1,
                col: 6 + 7 * MAX_DEPTH,
                offset: 5 + 7 * MAX_DEPTH,
            }
        );
        assert!(
            error.message.contains(&format!("deeper than {MAX_DEPTH}")),
            "{error}"
        );

        // Far more opening braces than any limit: still an error, never a crash.
        let hostile = "g () { ".repeat(100_000);
        assert!(parse(&hostile).is_err());
        Ok(())
    }

    #[test]
    fn every_prefix_parses_or_errors_without_panicking() -> R<()> {
        let src =
            "library ( \"x\" ) {\n  /* c */ values ( \\\n  \"1, 2\", // c\n  \"3\" \\\n ); }\n";
        let ends: Vec<usize> = src
            .char_indices()
            .map(|(offset, _)| offset)
            .chain(std::iter::once(src.len()))
            .collect();
        for end in ends {
            let prefix = &src[..end];
            match parse(prefix) {
                Ok(file) => assert!(file.span.end.offset <= end, "{prefix:?}"),
                Err(error) => assert!(error.span.end.offset <= end, "{prefix:?}: {error}"),
            }
        }
        assert_eq!(parse(src)?.items.len(), 1);
        assert!(parse("").is_err());
        assert!(parse(
            &src[..src
                .find("values (")
                .ok_or_else(|| TestError::Fail("no values".into()))?]
        )
        .is_err());
        Ok(())
    }
}
