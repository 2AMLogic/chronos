//! Boolean expressions of the Liberty `function` grammar: what a pin's
//! `function` attribute says and what the expression attributes of a cell's
//! `ff` and `latch` groups say.
//!
//! The grammar is the published one (Liberty Reference Manual R-2020.09,
//! ch. 3, "pin Group Description and Syntax", `function` Simple Attribute,
//! Table 19, "Valid Boolean Operators"; the same table opens ch. 2, "Group
//! Statements", for the expressions of every group): an identifier, the
//! constants `0` and `1`, the inversions `!` before and `'` after, the AND
//! operators `&`, `*` and white space, the OR operators `|` and `+`, the XOR
//! operator `^`, and parentheses. Inside an attribute string a pin name may
//! be enclosed in escaped quotes, as in `\"bus[0]\"`.
//!
//! A name may carry a subscript, read bare: `A[3]` is member 3 of the bus
//! `A`, and `A[0:3]` the members from 0 to 3, one name that an assignment is
//! asked for as written. The manual asks for the escaped quotes around a pin
//! name that begins with a number or contains special characters (ch. 3,
//! "pin Group Description and Syntax", `function` Simple Attribute), but its
//! own function statements write bus members bare: `(A[0] & B[0])` in
//! "Grouped Pins in a function Statement" (ch. 3), and `!A[0:1]`, `A[2]` and
//! `!A[3]` in Example 18, "Bus Description" (ch. 2, "cell and model Group
//! Description and Syntax", "bus Group"). So a subscript is read as part of
//! the name: a member number, or the first and last of a range around a
//! colon, which the manual lets run from high to low, with no white space in
//! it. Both endpoints are signed integers (ch. 1, "type Group"), so a
//! subscript may include a minus sign. White space before the bracket ends
//! the name. A missing or malformed index is reported inside the bracket.
//! Which members a cell declares is for the model to say
//! ([`Library::from_ast`](super::Library::from_ast)).
//!
//! The manual fixes the precedence in one sentence: "The precedence of the
//! operators is left to right, with inversion performed first, then XOR, then
//! AND, then OR." Inversion binds tightest and OR loosest, as in most
//! languages, but XOR binds tighter than AND, unlike C: `A ^ B & C` is
//! `(A ^ B) & C`. White space is an AND of the same precedence as `&`, so
//! `A B + C` is `(A & B) | C`.
//!
//! Parentheses and inversions nest at most [`MAX_NESTING`] levels deep, and
//! the tree grows by at most four levels per level of nesting, so no input
//! can exhaust the stack in the parser, in [`Expr::eval`] or when an
//! expression is dropped. A chain of one operator is one node however long.

use std::cell::Cell;
use std::ops::{Range, RangeInclusive};

use super::ast::{Pos, Span};
use super::ParseError;

/// The most levels of parentheses and inversions an expression may nest;
/// any deeper is a parse error, so hostile input cannot exhaust the stack.
pub const MAX_NESTING: usize = 128;

const ESCAPED_QUOTE: &str = r#"\""#;

/// A boolean expression of the Liberty `function` grammar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// `0` or `1`.
    Const(bool),
    /// A pin of the cell, a bus member or a range of them as written, `A[3]`
    /// or `A[0:3]`, or a state variable of its `ff` or `latch` group.
    Var(String),
    /// `!a` or `a'`.
    Not(Box<Expr>),
    /// The AND of its operands: `a & b`, `a * b` or `a b`.
    And(Vec<Expr>),
    /// The OR of its operands: `a | b` or `a + b`.
    Or(Vec<Expr>),
    /// The XOR of its operands: `a ^ b`.
    Xor(Vec<Expr>),
}

/// An expression and every name it uses, for the reader that checks the names.
pub(crate) struct Parsed<'a> {
    pub(crate) expr: Expr,
    /// Each identifier, in source order, with the span of its text.
    pub(crate) names: Vec<(Span, &'a str)>,
}

impl Expr {
    /// Positive and negative occurrences of a pin in a logic expression.
    /// An inversion swaps polarities and an XOR input can act in either sense.
    pub(super) fn polarities(&self, pin: &str) -> (bool, bool) {
        match self {
            Self::Const(_) => (false, false),
            Self::Var(name) => (name == pin, false),
            Self::Not(inner) => {
                let (positive, negative) = inner.polarities(pin);
                (negative, positive)
            }
            Self::And(terms) | Self::Or(terms) | Self::Xor(terms) => {
                let (mut positive, mut negative) = (false, false);
                for term in terms {
                    let (p, n) = term.polarities(pin);
                    positive |= p;
                    negative |= n;
                }
                if matches!(self, Self::Xor(_)) {
                    (positive || negative, positive || negative)
                } else {
                    (positive, negative)
                }
            }
        }
    }

    /// Parses the text of a `function` attribute or of an expression
    /// attribute of an `ff` or `latch` group.
    ///
    /// Operators of one precedence associate left to right, and a chain of
    /// one operator is one node however it was parenthesised: `(A ^ B) ^ C`
    /// and `A ^ B ^ C` give the same expression.
    ///
    /// # Errors
    ///
    /// Returns a [`ParseError`] at the text at fault when `text` is empty or
    /// is not an expression of the grammar: a parenthesis that is not closed,
    /// an operator without its operand, text after a complete expression, a
    /// character that is neither an operator nor part of a name, a subscript
    /// that is not a member number or a range of them, or parentheses and
    /// inversions nested deeper than [`MAX_NESTING`]. The input is never
    /// panicked on.
    ///
    /// # Examples
    ///
    /// ```
    /// use chronos::liberty::Expr;
    ///
    /// // White space is an AND, and XOR binds tighter than AND.
    /// let expr = Expr::parse("A B + C ^ D")?;
    /// assert_eq!(expr, Expr::parse("(A & B) | (C ^ D)")?);
    ///
    /// // Inversion comes first, and either spelling gives the same tree.
    /// assert_eq!(Expr::parse("!A B'")?, Expr::parse("A' & !B")?);
    ///
    /// // A subscript is part of the name, read bare or inside escaped quotes.
    /// assert_eq!(Expr::parse("A[0:1] + B[3]")?, Expr::parse(r#"\"A[0:1]\" + B[3]"#)?);
    /// assert_eq!(Expr::parse("B[3]")?, Expr::Var("B[3]".to_owned()));
    ///
    /// let of = |a, b, c, d| {
    ///     expr.eval(&|name| match name {
    ///         "A" => Some(a),
    ///         "B" => Some(b),
    ///         "C" => Some(c),
    ///         "D" => Some(d),
    ///         _ => None,
    ///     })
    /// };
    /// assert!(of(true, true, false, false));
    /// assert!(of(false, false, true, false));
    /// assert!(!of(false, false, true, true));
    /// assert!(!of(false, true, false, false));
    /// # Ok::<(), chronos::liberty::ParseError>(())
    /// ```
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        Ok(Self::read(text, Pos::START)?.expr)
    }

    /// [`Expr::parse`], also giving every name the expression uses with the
    /// span of its text, with positions counted from `origin`, the first
    /// character of `text`.
    pub(crate) fn read(text: &str, origin: Pos) -> Result<Parsed<'_>, ParseError> {
        let mut parser = Parser {
            text,
            at: 0,
            origin,
            counted: Cell::new((0, origin)),
            names: Vec::new(),
        };
        let mut deepest = 0;
        let expr = parser.expression(0, &mut deepest)?;
        parser.skip_space();
        if parser.at < text.len() {
            return Err(parser.expected("an operator or the end of the expression"));
        }
        Ok(Parsed {
            expr,
            names: parser.names,
        })
    }

    /// Whether every variable in this expression satisfies `predicate`.
    pub fn all_variables(&self, predicate: &impl Fn(&str) -> bool) -> bool {
        match self {
            Self::Const(_) => true,
            Self::Var(name) => predicate(name),
            Self::Not(arg) => arg.all_variables(predicate),
            Self::And(args) | Self::Or(args) | Self::Xor(args) => {
                args.iter().all(|arg| arg.all_variables(predicate))
            }
        }
    }

    /// The value of the expression under `assignment`, which gives the value
    /// of each name it is asked about.
    ///
    /// Give the value of every name the expression uses for a complete
    /// assignment. A name the assignment does not know, answering `None`,
    /// reads as `false`: the value is then the one the expression has with
    /// that name low. A name is asked for as written, a subscripted one
    /// included: `A[0:3]` is asked for as `A[0:3]`, never as `A[0]`. An
    /// `And`, `Or` or `Xor` without operands, which the parser never makes,
    /// is its identity: `true`, `false` and `false`.
    pub fn eval(&self, assignment: &dyn Fn(&str) -> Option<bool>) -> bool {
        match self {
            Self::Const(value) => *value,
            Self::Var(name) => assignment(name).unwrap_or(false),
            Self::Not(inner) => !inner.eval(assignment),
            Self::And(terms) => terms.iter().all(|term| term.eval(assignment)),
            Self::Or(terms) => terms.iter().any(|term| term.eval(assignment)),
            Self::Xor(terms) => terms
                .iter()
                .fold(false, |value, term| value ^ term.eval(assignment)),
        }
    }

    /// The `kind` of `terms`, which has at least one: a chain of one kind is
    /// one node, into which a parenthesised chain of the same kind is merged.
    fn chain(kind: Kind, terms: Vec<Expr>) -> Self {
        let mut flat: Vec<Expr> = Vec::with_capacity(terms.len());
        for term in terms {
            match (kind, term) {
                (Kind::And, Self::And(inner))
                | (Kind::Or, Self::Or(inner))
                | (Kind::Xor, Self::Xor(inner)) => flat.extend(inner),
                (_, other) => flat.push(other),
            }
        }
        if flat.len() == 1 {
            return flat.swap_remove(0);
        }
        kind.node(flat)
    }
}

/// The three binary operators, which differ only in the node they make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    And,
    Or,
    Xor,
}

impl Kind {
    fn node(self, terms: Vec<Expr>) -> Expr {
        match self {
            Self::And => Expr::And(terms),
            Self::Or => Expr::Or(terms),
            Self::Xor => Expr::Xor(terms),
        }
    }
}

/// The reader of one expression's text.
struct Parser<'a> {
    text: &'a str,
    /// The next byte to read.
    at: usize,
    /// The position of the first byte of `text` in the file.
    origin: Pos,
    /// The last byte index and its source position. Positions are usually
    /// requested in order, so each advances from the previous one.
    counted: Cell<(usize, Pos)>,
    names: Vec<(Span, &'a str)>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    /// Reads the byte at the cursor, which is there.
    fn bump(&mut self) {
        self.at += 1;
    }

    /// The first byte at or after `from` that is not white space: a `\` that
    /// ends its line continues the expression on the next.
    fn space_end(&self, from: usize) -> usize {
        let bytes = self.text.as_bytes();
        let mut at = from;
        loop {
            match bytes.get(at) {
                Some(byte) if byte.is_ascii_whitespace() => at += 1,
                Some(b'\\') if matches!(bytes.get(at + 1), Some(b'\n' | b'\r')) => at += 1,
                _ => return at,
            }
        }
    }

    /// Skips the white space at the cursor, and whether there was any.
    fn skip_space(&mut self) -> bool {
        let end = self.space_end(self.at);
        let skipped = end != self.at;
        self.at = end;
        skipped
    }

    /// Whether an inversion `'` follows the operand just read, possibly after
    /// white space; moves the cursor to it if so, and leaves the cursor if not.
    fn at_postfix(&mut self) -> bool {
        self.at_byte(b'\'')
    }

    /// Whether `wanted` is the next byte that is not white space; moves the
    /// cursor to it if so, and leaves the cursor where it is if not.
    fn at_byte(&mut self, wanted: u8) -> bool {
        let at = self.space_end(self.at);
        if self.text.as_bytes().get(at) == Some(&wanted) {
            self.at = at;
            true
        } else {
            false
        }
    }

    /// The position of the byte `index` bytes into the text.
    fn pos(&self, index: usize) -> Pos {
        let Some(prefix) = self.text.get(..index) else {
            return self.origin;
        };
        let (at, last) = self.counted.get();
        let pos = if at <= index {
            last.after(&prefix[at..])
        } else {
            self.origin.after(prefix)
        };
        self.counted.set((index, pos));
        pos
    }

    fn span(&self, range: Range<usize>) -> Span {
        Span::new(self.pos(range.start), self.pos(range.end))
    }

    fn error(&self, range: Range<usize>, message: impl Into<String>) -> ParseError {
        ParseError::new(self.span(range), message)
    }

    /// The error for what sits at the cursor, where `what` was expected.
    fn expected(&self, what: &str) -> ParseError {
        match self
            .text
            .get(self.at..)
            .and_then(|rest| rest.chars().next())
        {
            Some(found) => self.error(
                self.at..self.at + found.len_utf8(),
                format!("expected {what}, found '{found}'"),
            ),
            None => self.error(
                self.at..self.at,
                format!("expected {what}, found the end of the expression"),
            ),
        }
    }

    /// Reads a `(`, `!` or `'` at `depth`, the levels already around it.
    fn enter(&self, depth: usize) -> Result<(), ParseError> {
        if depth < MAX_NESTING {
            Ok(())
        } else {
            Err(self.error(
                self.at..self.at + 1,
                format!("parentheses and inversions may not nest deeper than {MAX_NESTING} levels"),
            ))
        }
    }

    /// An expression: ANDs joined by `|` or `+`, the loosest operator.
    /// `deepest` records the maximum nesting reached by any operand, so
    /// postfix inversions outside this expression can account for it.
    fn expression(&mut self, depth: usize, deepest: &mut usize) -> Result<Expr, ParseError> {
        let mut terms = vec![self.conjunction(depth, deepest)?];
        loop {
            if !(self.at_byte(b'|') || self.at_byte(b'+')) {
                return Ok(Expr::chain(Kind::Or, terms));
            }
            self.bump();
            terms.push(self.conjunction(depth, deepest)?);
        }
    }

    /// XORs of inverted operands, joined by `&`, `*` or white space.
    fn conjunction(&mut self, depth: usize, deepest: &mut usize) -> Result<Expr, ParseError> {
        let mut terms = vec![self.xor(depth, deepest)?];
        loop {
            let spaced = self.skip_space();
            let joined = match self.peek() {
                Some(b'&' | b'*') => {
                    self.bump();
                    true
                }
                // White space is an AND where another operand follows.
                _ if spaced && self.starts_operand() => true,
                _ => false,
            };
            if !joined {
                return Ok(Expr::chain(Kind::And, terms));
            }
            terms.push(self.xor(depth, deepest)?);
        }
    }

    /// Inverted operands joined by `^`, which the manual binds tighter
    /// than AND.
    fn xor(&mut self, depth: usize, deepest: &mut usize) -> Result<Expr, ParseError> {
        let mut terms = vec![self.inversion(depth, deepest)?];
        loop {
            if !self.at_byte(b'^') {
                return Ok(Expr::chain(Kind::Xor, terms));
            }
            self.bump();
            terms.push(self.inversion(depth, deepest)?);
        }
    }

    /// An operand with the `!` inversions before it.
    fn inversion(&mut self, depth: usize, deepest: &mut usize) -> Result<Expr, ParseError> {
        self.skip_space();
        if self.peek() != Some(b'!') {
            return self.atom(depth, deepest);
        }
        self.enter(depth)?;
        self.bump();
        Ok(Expr::Not(Box::new(self.inversion(depth + 1, deepest)?)))
    }

    /// One operand: a parenthesised expression, a name or a constant, with
    /// the `'` inversions after it.
    fn atom(&mut self, depth: usize, deepest: &mut usize) -> Result<Expr, ParseError> {
        self.skip_space();
        let mut level = depth;
        let mut expr = match self.peek() {
            Some(b'(') => {
                self.enter(depth)?;
                self.bump();
                let inner = self.expression(depth + 1, &mut level)?;
                self.skip_space();
                if self.peek() != Some(b')') {
                    return Err(self.expected("')'"));
                }
                self.bump();
                inner
            }
            Some(byte) if is_name(byte) => self.name()?,
            Some(b'\\') if self.at_quoted_name() => self.quoted_name()?,
            _ => return Err(self.expected("an expression")),
        };
        while self.at_postfix() {
            self.enter(level)?;
            level += 1;
            self.bump();
            expr = Expr::Not(Box::new(expr));
        }
        *deepest = (*deepest).max(level);
        Ok(expr)
    }

    fn at_quoted_name(&self) -> bool {
        self.text[self.at..].starts_with(ESCAPED_QUOTE)
    }

    fn starts_operand(&self) -> bool {
        self.peek().is_some_and(is_name)
            || matches!(self.peek(), Some(b'(' | b'!'))
            || self.at_quoted_name()
    }

    /// The escaped quotes delimit the name inside the Liberty string.
    /// Operators and digits between them are part of the name.
    fn quoted_name(&mut self) -> Result<Expr, ParseError> {
        let start = self.at + ESCAPED_QUOTE.len();
        let Some((name, _)) = self.text[start..].split_once(ESCAPED_QUOTE) else {
            return Err(self.error(self.at..start, "unterminated quoted name"));
        };
        let end = start + name.len();
        self.at = end + ESCAPED_QUOTE.len();
        if name.is_empty() {
            return Err(self.error(start..end, "expected a nonempty quoted name"));
        }
        Ok(self.variable(start..end, name))
    }

    fn variable(&mut self, range: Range<usize>, name: &'a str) -> Expr {
        self.names.push((self.span(range), name));
        Expr::Var(name.to_owned())
    }

    /// The name or constant at the cursor, with the subscript after a name:
    /// `A[3]` is member 3 of bus `A`, and `A[0:3]` its members from 0 to 3.
    /// The constants `0` and `1` take no subscript.
    ///
    /// # Errors
    ///
    /// A bracket that is not closed, or that does not hold a member number
    /// or two around a colon, is reported where it goes wrong.
    fn name(&mut self) -> Result<Expr, ParseError> {
        let start = self.at;
        while self.peek().is_some_and(is_name) {
            self.at += 1;
        }
        let text = self.text.get(start..self.at).unwrap_or("");
        match text {
            "0" => Ok(Expr::Const(false)),
            "1" => Ok(Expr::Const(true)),
            _ => {
                if self.peek() == Some(b'[') {
                    self.subscript()?;
                }
                let text = self.text.get(start..self.at).unwrap_or("");
                Ok(self.variable(start..self.at, text))
            }
        }
    }

    /// Reads `[3]` or `[0:3]` at the cursor: a member number, or the first
    /// and the last of a range of members around a colon, up to its `]`.
    fn subscript(&mut self) -> Result<(), ParseError> {
        self.bump();
        self.member_index()?;
        if self.peek() == Some(b':') {
            self.bump();
            self.member_index()?;
        }
        if self.peek() != Some(b']') {
            return Err(self.expected("']'"));
        }
        self.bump();
        Ok(())
    }

    /// Reads a decimal member index, including its optional minus sign.
    fn member_index(&mut self) -> Result<(), ParseError> {
        if self.peek() == Some(b'-') {
            self.bump();
        }
        if !self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            return Err(self.expected("a member number"));
        }
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.at += 1;
        }
        Ok(())
    }
}

/// Whether `byte` is part of a name, as `A`, `_B` or `A0` are written.
fn is_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Canonically spelled signed decimal indices. Keep the full magnitude of
/// previously supported unsigned indices when comparing signed intervals.
fn member_number(text: &str) -> Option<i128> {
    let number: i128 = text.parse().ok()?;
    (number.unsigned_abs() <= u128::from(u64::MAX) && number.to_string() == text).then_some(number)
}

/// The number field of a member name, independent of the bus naming style.
pub(crate) fn member_range(field: &str) -> Option<RangeInclusive<i128>> {
    let Some((first, last)) = field.split_once(':') else {
        let n = member_number(field)?;
        return Some(n..=n);
    };
    let first = member_number(first)?;
    let last = member_number(last)?;
    Some(first.min(last)..=first.max(last))
}

/// The bus and the member numbers a subscripted name names: `A[3]` is
/// member 3 of bus `A`, and `A[0:3]` its members from 0 to 3, whichever way
/// the range is written. A name without such a subscript gives `None`.
pub(crate) fn bus_members(name: &str) -> Option<(&str, RangeInclusive<i128>)> {
    let (bus, index) = name.split_once('[')?;
    let index = index.strip_suffix(']')?;
    if bus.is_empty() || bus.contains(']') || index.contains(['[', ']']) {
        return None;
    }
    Some((bus, member_range(index)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liberty::test_util::{at, end, TestError, R};

    fn var(name: &str) -> Expr {
        Expr::Var(name.to_owned())
    }

    fn not(expr: Expr) -> Expr {
        Expr::Not(Box::new(expr))
    }

    fn and(terms: Vec<Expr>) -> Expr {
        Expr::And(terms)
    }

    fn or(terms: Vec<Expr>) -> Expr {
        Expr::Or(terms)
    }

    fn xor(terms: Vec<Expr>) -> Expr {
        Expr::Xor(terms)
    }

    /// The value of `expr` under the four inputs, each named by its letter.
    fn value(expr: &Expr, a: bool, b: bool, c: bool, d: bool) -> bool {
        expr.eval(&|name| match name {
            "A" => Some(a),
            "B" => Some(b),
            "C" => Some(c),
            "D" => Some(d),
            _ => None,
        })
    }

    fn error(text: &str) -> R<ParseError> {
        match Expr::parse(text) {
            Err(error) => Ok(error),
            Ok(expr) => Err(TestError::Fail(format!("parsed {expr:?}"))),
        }
    }

    #[test]
    fn every_operator_reads_with_the_precedence_the_manual_states() -> R<()> {
        let (a, b, c, d) = (var("A"), var("B"), var("C"), var("D"));

        // AND is `&`, `*` or white space, and they mix.
        assert_eq!(Expr::parse("A B")?, and(vec![a.clone(), b.clone()]));
        assert_eq!(Expr::parse("A & B")?, Expr::parse("A*B")?);
        assert_eq!(
            Expr::parse("A&B *C")?,
            and(vec![a.clone(), b.clone(), c.clone()])
        );
        assert_eq!(
            Expr::parse("A B C")?,
            and(vec![a.clone(), b.clone(), c.clone()])
        );
        assert_eq!(Expr::parse("A B C")?, Expr::parse("A & B & C")?);

        // White space AND with parenthesised operands.
        assert_eq!(
            Expr::parse("(A B) (C D)")?,
            and(vec![a.clone(), b.clone(), c.clone(), d.clone()])
        );
        assert_eq!(
            Expr::parse("(A + B) (C + D)")?,
            and(vec![
                or(vec![a.clone(), b.clone()]),
                or(vec![c.clone(), d.clone()])
            ])
        );
        assert_eq!(
            Expr::parse("(A' B) (C D')")?,
            and(vec![not(a.clone()), b.clone(), c.clone(), not(d.clone())])
        );
        assert_eq!(
            Expr::parse("!(A B) (C + D)")?,
            and(vec![
                not(and(vec![a.clone(), b.clone()])),
                or(vec![c.clone(), d.clone()])
            ])
        );

        // White space before a `!` or after a `'` is an AND, not part of the operand.
        assert_eq!(Expr::parse("A !B")?, and(vec![a.clone(), not(b.clone())]));
        assert_eq!(
            Expr::parse("!A B'")?,
            and(vec![not(a.clone()), not(b.clone())])
        );
        assert_eq!(Expr::parse("A' B")?, Expr::parse("!A B")?);
        assert_eq!(Expr::parse("A ' B")?, and(vec![not(a.clone()), b.clone()]));
        assert_eq!(
            Expr::parse("A '' B")?,
            and(vec![not(not(a.clone())), b.clone()])
        );

        // OR is `|` or `+`, the loosest operator.
        assert_eq!(Expr::parse("A | B")?, Expr::parse("A + B")?);
        assert_eq!(
            Expr::parse("A B + C")?,
            or(vec![and(vec![a.clone(), b.clone()]), c.clone()])
        );
        assert_eq!(Expr::parse("A B + C")?, Expr::parse("(A&B)|C")?);
        assert_eq!(
            Expr::parse("A | B C")?,
            or(vec![a.clone(), and(vec![b.clone(), c.clone()])])
        );
        assert_eq!(
            Expr::parse("A + B + C")?,
            or(vec![a.clone(), b.clone(), c.clone()])
        );
        assert_eq!(
            Expr::parse("A B C + D E")?,
            Expr::parse("(A & B & C) | (D E)")?
        );

        // XOR binds tighter than AND, which binds tighter than OR.
        assert_eq!(
            Expr::parse("A ^ B & C")?,
            and(vec![xor(vec![a.clone(), b.clone()]), c.clone()])
        );
        assert_eq!(Expr::parse("A ^ B C")?, Expr::parse("A ^ B & C")?);
        assert_eq!(
            Expr::parse("A & B | C ^ D")?,
            or(vec![
                and(vec![a.clone(), b.clone()]),
                xor(vec![c.clone(), d.clone()])
            ])
        );
        assert_eq!(
            Expr::parse("A | B ^ C")?,
            or(vec![a.clone(), xor(vec![b.clone(), c.clone()])])
        );
        assert_eq!(
            Expr::parse("A B | C ^ D")?,
            or(vec![
                and(vec![a.clone(), b.clone()]),
                xor(vec![c.clone(), d.clone()])
            ])
        );
        assert_eq!(
            Expr::parse("A ^ B + C")?,
            or(vec![xor(vec![a.clone(), b.clone()]), c.clone()])
        );

        // Operators of one precedence run left to right, and a chain is one node.
        assert_eq!(
            Expr::parse("A ^ B ^ C")?,
            xor(vec![a.clone(), b.clone(), c.clone()])
        );
        assert_eq!(Expr::parse("(A ^ B) ^ C")?, Expr::parse("A ^ (B ^ C)")?);
        assert_eq!(Expr::parse("(A B) C")?, Expr::parse("A (B C)")?);
        assert_eq!(Expr::parse("(A | B) | C")?, Expr::parse("A | (B | C)")?);
        assert_eq!(
            Expr::parse("A ^ (B C)")?,
            xor(vec![a.clone(), and(vec![b.clone(), c.clone()])])
        );
        assert_eq!(
            Expr::parse("A (B + C)")?,
            and(vec![a.clone(), or(vec![b.clone(), c.clone()])])
        );

        // Inversion comes first, and `!` and `'` give the same tree.
        assert_eq!(Expr::parse("!A")?, Expr::parse("A'")?);
        assert_eq!(Expr::parse("!A B")?, and(vec![not(a.clone()), b.clone()]));
        assert_eq!(
            Expr::parse("A' B'")?,
            and(vec![not(a.clone()), not(b.clone())])
        );
        assert_eq!(Expr::parse("(A B)'")?, not(and(vec![a.clone(), b.clone()])));
        assert_eq!(
            Expr::parse("(A + B)'")?,
            not(or(vec![a.clone(), b.clone()]))
        );
        assert_eq!(Expr::parse("!A ^ B")?, xor(vec![not(a.clone()), b.clone()]));
        assert_eq!(
            Expr::parse("A !B ^ C")?,
            and(vec![a.clone(), xor(vec![not(b.clone()), c.clone()])])
        );
        // Two inversions are kept as written, not folded away.
        assert_eq!(Expr::parse("!!A")?, not(not(var("A"))));
        assert_eq!(Expr::parse("A''")?, Expr::parse("!!A")?);
        assert_eq!(Expr::parse("A ''")?, Expr::parse("!!A")?);

        // The constants, and names that begin with a digit or contain an underscore.
        assert_eq!(Expr::parse("1")?, Expr::Const(true));
        assert_eq!(Expr::parse("0")?, Expr::Const(false));
        assert_eq!(Expr::parse("1'")?, not(Expr::Const(true)));
        assert_eq!(Expr::parse("!0")?, not(Expr::Const(false)));
        assert_eq!(Expr::parse("A 1")?, and(vec![a.clone(), Expr::Const(true)]));
        assert_eq!(
            Expr::parse("A + 0")?,
            or(vec![a.clone(), Expr::Const(false)])
        );
        assert_eq!(Expr::parse("A0 _B1")?, and(vec![var("A0"), var("_B1")]));
        assert_eq!(Expr::parse("(A)")?, var("A"));
        assert_eq!(Expr::parse("((A))")?, var("A"));
        Ok(())
    }

    #[test]
    fn the_values_match_the_hand_evaluated_tables() -> R<()> {
        // XOR binds tighter than AND: `A ^ B & C` is `(A ^ B) & C`, not `A ^ (B & C)`.
        let read = Expr::parse("A ^ B & C")?;
        let tight = and(vec![xor(vec![var("A"), var("B")]), var("C")]);
        let loose = xor(vec![var("A"), and(vec![var("B"), var("C")])]);
        for a in [false, true] {
            for b in [false, true] {
                for c in [false, true] {
                    assert_eq!(value(&read, a, b, c, false), (a ^ b) & c, "{a} {b} {c}");
                    assert_eq!(value(&read, a, b, c, false), value(&tight, a, b, c, false));
                    assert_eq!(value(&loose, a, b, c, false), a ^ (b & c), "{a} {b} {c}");
                }
            }
        }
        // The two readings differ: A high with B and C low.
        assert!(!value(&read, true, false, false, false));
        assert!(value(&loose, true, false, false, false));

        // White space is an AND like `&`: `A B + C` is `(A & B) | C`, not `A & (B | C)`.
        let read = Expr::parse("A B + C")?;
        let other = and(vec![var("A"), or(vec![var("B"), var("C")])]);
        for a in [false, true] {
            for b in [false, true] {
                for c in [false, true] {
                    assert_eq!(value(&read, a, b, c, false), a & b | c, "{a} {b} {c}");
                    assert_eq!(value(&other, a, b, c, false), a & (b | c), "{a} {b} {c}");
                }
            }
        }
        // They differ with A low and C high.
        assert!(value(&read, false, false, true, false));
        assert!(!value(&other, false, false, true, false));

        // Inside an AND chain, the XOR is taken first: `A & B ^ C D` is
        // `A & (B ^ C) & D`, not `(A & B) ^ (C & D)`.
        let read = Expr::parse("A & B ^ C D")?;
        for a in [false, true] {
            for b in [false, true] {
                for c in [false, true] {
                    for d in [false, true] {
                        assert_eq!(value(&read, a, b, c, d), a & (b ^ c) & d, "{a} {b} {c} {d}");
                    }
                }
            }
        }
        assert!(value(&read, true, true, false, true));
        assert!(value(&read, true, false, true, true));
        assert!(!value(&read, true, true, true, true));
        assert!(!value(&read, false, false, true, true));

        // A long chain of each operator.
        assert!(value(&Expr::parse("A B C D")?, true, true, true, true));
        assert!(!value(&Expr::parse("A B C D")?, true, true, false, true));
        assert!(value(
            &Expr::parse("A + B + C + D")?,
            false,
            false,
            false,
            true
        ));
        assert!(!value(
            &Expr::parse("A + B + C + D")?,
            false,
            false,
            false,
            false
        ));
        assert!(!value(
            &Expr::parse("A ^ B ^ C ^ D")?,
            true,
            true,
            true,
            true
        ));
        assert!(!value(
            &Expr::parse("A ^ B ^ C ^ D")?,
            true,
            false,
            false,
            true
        ));
        assert!(value(
            &Expr::parse("A ^ B ^ C ^ D")?,
            true,
            false,
            false,
            false
        ));

        // Inversion, on either side, with every operator.
        assert!(value(&Expr::parse("A'")?, false, false, false, false));
        assert!(!value(&Expr::parse("!A")?, true, false, false, false));
        assert!(value(&Expr::parse("!A B'")?, false, false, false, false));
        assert!(!value(&Expr::parse("!A B'")?, false, true, false, false));
        assert!(value(&Expr::parse("(A + B)'")?, false, false, false, false));
        assert!(value(&Expr::parse("A' + B")?, false, false, false, false));
        assert!(value(&Expr::parse("A' ^ B")?, false, false, false, false));
        assert!(!value(&Expr::parse("A' ^ B")?, false, true, false, false));

        // The constants.
        assert!(value(&Expr::parse("A 1")?, true, false, false, false));
        assert!(!value(&Expr::parse("A 1")?, false, false, false, false));
        assert!(value(&Expr::parse("A + 1")?, false, false, false, false));
        assert!(!value(&Expr::parse("A + 0")?, false, false, false, false));
        Ok(())
    }

    #[test]
    fn eval_reads_a_name_the_assignment_lacks_as_false() -> R<()> {
        let only_a = |name: &str| (name == "A").then_some(true);
        assert!(Expr::parse("A + B C")?.eval(&only_a));
        assert!(!Expr::parse("B C")?.eval(&only_a));
        assert!(Expr::parse("B'")?.eval(&only_a));
        // An answer of `None` is a name the assignment does not know.
        assert!(!Expr::parse("A B")?.eval(&|name| (name == "A").then_some(true)));
        // A chain without operands, which the parser never makes, is its identity.
        assert!(Expr::And(Vec::new()).eval(&only_a));
        assert!(!Expr::Or(Vec::new()).eval(&only_a));
        assert!(!Expr::Xor(Vec::new()).eval(&only_a));
        assert!(!Expr::And(vec![Expr::Const(false)]).eval(&only_a));
        Ok(())
    }

    #[test]
    fn a_line_continuation_and_the_layout_change_nothing() -> R<()> {
        let reference = Expr::parse("A B + C")?;
        for text in [
            "A \\\n B + C",
            "A\\\nB + C",
            "A B \\\n + C",
            " A  B+C ",
            "A\tB\n+C",
            "A \\\r\n B + C",
            "  A\r\nB +\tC  ",
            "A\\\r\nB\\\r\n+ C",
        ] {
            assert_eq!(Expr::parse(text)?, reference, "{text:?}");
        }
        // A backslash that continues a line is not an inversion or an operator of its own.
        assert_eq!(Expr::parse("A \\\n \\\n B")?, Expr::parse("A B")?);
        Ok(())
    }

    #[test]
    fn malformed_expressions_are_reported_at_the_text_at_fault() -> R<()> {
        let cases = [
            ("", "an expression", None, 0),
            ("   ", "an expression", None, 0),
            ("A &", "an expression", None, 0),
            ("A +  ", "an expression", None, 0),
            ("A ^", "an expression", None, 0),
            ("A *", "an expression", None, 0),
            ("!", "an expression", None, 0),
            ("A !", "an expression", None, 0),
            ("(A", "')'", None, 0),
            ("(A + B", "')'", None, 0),
            ("((A)", "')'", None, 0),
            ("(", "an expression", None, 0),
            (")", "an expression", Some(")"), 0),
            ("'", "an expression", Some("'"), 0),
            ("()", "an expression", Some(")"), 0),
            ("A ()", "an expression", Some(")"), 0),
            ("A + + B", "an expression", Some("+"), 1),
            ("A & & B", "an expression", Some("&"), 1),
            ("A * * B", "an expression", Some("*"), 1),
            ("A ^ ^ B", "an expression", Some("^"), 1),
            ("+ A", "an expression", Some("+"), 0),
            ("& A", "an expression", Some("&"), 0),
            ("* A", "an expression", Some("*"), 0),
            ("^ A", "an expression", Some("^"), 0),
            (
                "A)",
                "an operator or the end of the expression",
                Some(")"),
                0,
            ),
            (
                "A B)",
                "an operator or the end of the expression",
                Some(")"),
                0,
            ),
            (
                "(A))",
                "an operator or the end of the expression",
                Some(")"),
                1,
            ),
            (
                "A(B)",
                "an operator or the end of the expression",
                Some("("),
                0,
            ),
            (
                "(A)(B)",
                "an operator or the end of the expression",
                Some("("),
                1,
            ),
            (
                "A'B",
                "an operator or the end of the expression",
                Some("B"),
                0,
            ),
            (
                "A @ B",
                "an operator or the end of the expression",
                Some("@"),
                0,
            ),
            (
                "A ~ B",
                "an operator or the end of the expression",
                Some("~"),
                0,
            ),
            (
                "A # B",
                "an operator or the end of the expression",
                Some("#"),
                0,
            ),
            (
                "A - B",
                "an operator or the end of the expression",
                Some("-"),
                0,
            ),
            (
                "A = B",
                "an operator or the end of the expression",
                Some("="),
                0,
            ),
            (
                "A . B",
                "an operator or the end of the expression",
                Some("."),
                0,
            ),
            (
                "A [0]",
                "an operator or the end of the expression",
                Some("["),
                0,
            ),
            // A subscript that is not a member number or a range of them.
            ("A[0", "']'", None, 0),
            ("A[0:3", "']'", None, 0),
            ("A[", "a member number", None, 0),
            ("A[]", "a member number", Some("]"), 0),
            ("A[x]", "a member number", Some("x"), 0),
            ("A[0:", "a member number", None, 0),
            ("A[0:x]", "a member number", Some("x"), 0),
            ("A[0:1:2]", "']'", Some(":"), 1),
            ("A[-]", "a member number", Some("]"), 0),
            ("A[ 0]", "a member number", Some(" "), 0),
            // One subscript ends the name: the next bracket is an operator expected.
            (
                "A[0][1]",
                "an operator or the end of the expression",
                Some("["),
                1,
            ),
            // The constants take no subscript.
            (
                "0[1]",
                "an operator or the end of the expression",
                Some("["),
                0,
            ),
            (
                "1[0:1]",
                "an operator or the end of the expression",
                Some("["),
                0,
            ),
            ("\"1A\"", "an expression", Some("\""), 0),
            (
                "A \"2B\"",
                "an operator or the end of the expression",
                Some("\""),
                0,
            ),
            (
                "A\\",
                "an operator or the end of the expression",
                Some("\\"),
                0,
            ),
            (
                "A \\x B",
                "an operator or the end of the expression",
                Some("\\"),
                0,
            ),
            (
                "A é",
                "an operator or the end of the expression",
                Some("é"),
                0,
            ),
            (
                "A ’",
                "an operator or the end of the expression",
                Some("’"),
                0,
            ),
        ];
        // (src, what was expected, the text found where it was expected, and
        // which occurrence of that text), with `None` for the end.
        for (src, expected, found, n) in cases {
            let error = error(src)?;
            let message = match found {
                Some(found) => format!("expected {expected}, found '{found}'"),
                None => format!("expected {expected}, found the end of the expression"),
            };
            assert_eq!(error.message, message, "{src:?}");
            let span = match found {
                Some(found) => at(src, found, n)?,
                None => end(src),
            };
            assert_eq!(error.span, span, "{src:?}: {error}");
            assert_eq!(error.to_string(), format!("{}: {}", span.start, message));
        }
        Ok(())
    }

    #[test]
    fn names_carry_their_position_in_the_file() -> R<()> {
        let src = "A\n B' +\n  (C0 1)";
        let origin = Pos {
            line: 3,
            col: 5,
            offset: 10,
        };
        let names = Expr::read(src, origin)?.names;
        let pos = |line, col, offset| Pos { line, col, offset };
        assert_eq!(
            names,
            [
                (Span::new(pos(3, 5, 10), pos(3, 6, 11)), "A"),
                (Span::new(pos(4, 2, 13), pos(4, 3, 14)), "B"),
                (Span::new(pos(5, 4, 21), pos(5, 6, 23)), "C0"),
            ]
        );
        for (span, name) in names {
            assert_eq!(
                src.get(span.start.offset - 10..span.end.offset - 10),
                Some(name)
            );
        }
        // A constant is not a name, and an error is located from the origin too.
        let error = Expr::read("A\n (B", origin)
            .err()
            .ok_or_else(|| TestError::Fail("parsed".into()))?;
        assert_eq!(error.span, Span::at(pos(4, 4, 15)));
        assert_eq!(
            error.to_string(),
            "4:4: expected ')', found the end of the expression"
        );
        Ok(())
    }

    #[test]
    fn malformed_quoted_names_report_the_delimiter() -> R<()> {
        let unterminated = r#"A \"bus[0]"#;
        assert_eq!(
            error(unterminated)?.span,
            at(unterminated, ESCAPED_QUOTE, 0)?
        );
        let empty = r#"\"\""#;
        assert_eq!(
            error(empty)?.span,
            Span::at(at(empty, ESCAPED_QUOTE, 1)?.start)
        );
        Ok(())
    }

    #[test]
    fn a_subscript_makes_a_bus_member_or_a_range_part_of_the_name() -> R<()> {
        // A member and a range of members are names, read bare, and the
        // escaped quotes around the same name give the same expression.
        for text in ["A[3]", "A[0:3]", "A[3:0]", "A[-1]", "A[1:-2]"] {
            let bare = Expr::parse(text)?;
            assert_eq!(bare, var(text), "{text}");
            assert_eq!(bare, Expr::parse(&format!(r#"\"{text}\""#))?, "{text}");
        }
        // Inverted on either side, and among the operators.
        assert_eq!(Expr::parse("A[3]'")?, not(var("A[3]")));
        assert_eq!(Expr::parse("!A[3]")?, not(var("A[3]")));
        assert_eq!(Expr::parse("A[3]''")?, not(not(var("A[3]"))));
        assert_eq!(
            Expr::parse("A[0:1] B[2] + C")?,
            or(vec![and(vec![var("A[0:1]"), var("B[2]")]), var("C")])
        );
        assert_eq!(
            Expr::parse("(A[3] ^ B[0:1]) & !C")?,
            and(vec![xor(vec![var("A[3]"), var("B[0:1]")]), not(var("C"))])
        );
        // A long member number is a name like any other.
        let long = format!("A[{}]", "9".repeat(40));
        assert_eq!(Expr::parse(&long)?, var(&long));

        // The value comes from the assignment, asked for the name as written.
        let expr = Expr::parse("!A[0:1] + B[2]")?;
        for (high, value) in [("A[0:1]", false), ("B[2]", true), ("", true)] {
            assert_eq!(
                expr.eval(&|name| Some(name == high)),
                value,
                "only {high:?} high"
            );
        }
        Ok(())
    }

    #[test]
    fn a_subscripted_name_carries_the_span_of_its_whole_text() -> R<()> {
        let src = "A[3] B[0:1]' +\n  (C7 A[18446744073709551615])";
        let names = Expr::read(src, Pos::START)?.names;
        let read: Vec<_> = names.iter().map(|(_, name)| *name).collect();
        assert_eq!(read, ["A[3]", "B[0:1]", "C7", "A[18446744073709551615]"]);
        for (span, name) in names {
            assert_eq!(&src[span.start.offset..span.end.offset], name);
            assert_eq!(span, at(src, name, 0)?);
        }
        Ok(())
    }

    #[test]
    fn a_subscripted_name_splits_into_its_bus_and_its_member_numbers() {
        assert_eq!(bus_members("A[3]"), Some(("A", 3..=3)));
        assert_eq!(bus_members("A_0[12]"), Some(("A_0", 12..=12)));
        // A range runs from its lesser number to its greater, whichever way
        // it is written.
        assert_eq!(bus_members("A[0:3]"), Some(("A", 0..=3)));
        assert_eq!(bus_members("A[3:0]"), Some(("A", 0..=3)));
        assert_eq!(bus_members("A[7:7]"), Some(("A", 7..=7)));
        assert_eq!(
            bus_members("A[0:18446744073709551615]"),
            Some(("A", 0..=i128::from(u64::MAX)))
        );
        // Anything else is a name without a subscript: not a bus, or numbers
        // that are not written as the reader writes them.
        for name in [
            "A",
            "A3",
            "A]",
            "A[3",
            "A[3]]",
            "[3]",
            "A[]",
            "A[0:]",
            "A[:3]",
            "A[0:3:4]",
            "A[-0]",
            "A[-01]",
            "A[+1]",
            "A[ 3]",
            "A[03]",
            "A[0:03]",
            "A[3.0]",
            "A[18446744073709551616]",
            "A[0:99999999999999999999]",
            "BusAPin3",
        ] {
            assert_eq!(bus_members(name), None, "{name:?}");
        }
    }

    #[test]
    fn postfix_depth_includes_the_deepest_parenthesised_operand() -> R<()> {
        // Each branch has one enclosing parenthesis. The deeper branch may
        // appear on either side of any of the binary operators.
        let prefix = "!".repeat(MAX_NESTING - 2);
        for op in ["+", "&", "^", " "] {
            for inner in [format!("{prefix}A{op}B"), format!("B{op}{prefix}A")] {
                let limit = format!("({inner})'");
                Expr::parse(&limit)?;
                let over = format!("{limit}'");
                assert_eq!(error(&over)?.span, at(&over, "'", 1)?);
            }
        }
        // Siblings have independent nesting budgets.
        let full = format!("A{}", "'".repeat(MAX_NESTING));
        Expr::parse(&format!("{full} + {full}"))?;
        Ok(())
    }

    #[test]
    fn deep_nesting_and_long_chains_never_overflow() -> R<()> {
        let nest = |count: usize, open: &str, text: &str, close: &str| {
            format!(
                "{open}{text}{close}",
                open = open.repeat(count),
                close = close.repeat(count)
            )
        };
        // As deep as the limit reads; one level deeper is an error at the parenthesis.
        assert_eq!(Expr::parse(&nest(MAX_NESTING, "(", "A", ")"))?, var("A"));
        assert_eq!(
            Expr::parse(&nest(MAX_NESTING, "!", "A", ""))?,
            Expr::parse(&nest(MAX_NESTING - 1, "!", "!A", ""))?
        );
        assert_eq!(
            Expr::parse(&nest(MAX_NESTING, "", "A", "'"))?,
            Expr::parse(&nest(MAX_NESTING - 1, "", "A'", "'"))?
        );
        for (open, text, close) in [("(", "A", ")"), ("!", "A", ""), ("", "A", "'")] {
            let src = nest(MAX_NESTING + 1, open, text, close);
            let error = error(&src)?;
            assert_eq!(
                error.message, "parentheses and inversions may not nest deeper than 128 levels",
                "{open:?}{close:?}"
            );
            assert_eq!(
                error.span,
                at(&src, if open.is_empty() { "'" } else { open }, MAX_NESTING)?
            );
        }
        // Far past the limit: still an error, never a crash.
        for src in [
            "(".repeat(1_000_000),
            "!".repeat(1_000_000),
            format!("A{}", "'".repeat(1_000_000)),
            "(".repeat(500_000) + &"!".repeat(500_000) + "A" + &")".repeat(500_000),
        ] {
            assert!(Expr::parse(&src).is_err(), "{} bytes", src.len());
        }
        // A long chain of one operator is one flat node, and reads, evaluates and drops.
        let chain = |operator: &str, count: usize| {
            let mut src = String::from("A");
            for _ in 0..count {
                src.push_str(operator);
            }
            src
        };
        // The value with A alone high, and with B alone high: 200,000 B's
        // XOR to nothing.
        for (operator, kind, alone) in [
            (" & B", 0, (false, false)),
            (" * B", 0, (false, false)),
            (" B", 0, (false, false)),
            (" | B", 1, (true, true)),
            (" + B", 1, (true, true)),
            (" ^ B", 2, (true, false)),
        ] {
            let src = chain(operator, 200_000);
            let expr = Expr::parse(&src)?;
            let terms = match &expr {
                Expr::And(terms) if kind == 0 => terms,
                Expr::Or(terms) if kind == 1 => terms,
                Expr::Xor(terms) if kind == 2 => terms,
                other => return Err(TestError::Fail(format!("not a flat chain: {other:?}"))),
            };
            assert_eq!(terms.len(), 200_001, "{operator:?}");
            assert_eq!(
                expr.eval(&|name| Some(name == "A")),
                alone.0,
                "{operator:?}"
            );
            assert_eq!(
                expr.eval(&|name| Some(name == "B")),
                alone.1,
                "{operator:?}"
            );
        }
        // Every precedence at once, repeated: the depth stays that of one repetition.
        let mut src = String::from("A");
        for _ in 0..50_000 {
            src.push_str(" & B | C ^ (D !E)' + (A' B)");
        }
        let expr = Expr::parse(&src)?;
        assert!(expr.eval(&|_: &str| Some(false)));
        Ok(())
    }

    /// A small deterministic generator, so the tests need no dependency.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    #[test]
    fn random_token_strings_parse_or_error_without_panicking() {
        let tokens = [
            "A", "B", "C", "D", "E", "0", "1", "A0", "_x", "!", "'", "&", "*", "|", "+", "^", "(",
            ")", " ", "", "\t", "\n", "\\", "\\\n", "\"", "é", "’", "@", "~", "-", "[", "]", ":",
            "A[0:3]",
        ];
        let mut rng = Rng(0x59_2026_1221);
        let (mut parsed, mut rejected) = (0, 0);
        for _ in 0..40_000 {
            let mut src = String::new();
            for _ in 0..rng.below(28) {
                src.push_str(tokens[rng.below(tokens.len())]);
            }
            match Expr::parse(&src) {
                Ok(expr) => {
                    parsed += 1;
                    let _ = expr.eval(&|name| Some(name == "A"));
                    let _ = expr.eval(&|name| (name != "A").then_some(false));
                    assert_eq!(Expr::parse(&src), Ok(expr));
                }
                Err(error) => {
                    rejected += 1;
                    assert!(error.span.end.offset <= src.len(), "{src:?}: {error}");
                    assert!(!error.message.is_empty(), "{src:?}");
                }
            }
        }
        assert!(
            parsed > 0 && rejected > 0,
            "{parsed} parsed, {rejected} rejected"
        );
        // Every prefix of one expression that uses every construct.
        let src = " !A (B C' + (D * !E ^ 1)') (0 + A0 _x) \\\n & F' A[3] B[0:1]' ";
        for (end, _) in src.char_indices() {
            let prefix = &src[..end];
            if let Err(error) = Expr::parse(prefix) {
                assert!(error.span.end.offset <= end, "{prefix:?}: {error}");
            }
        }
        assert!(Expr::parse(src).is_ok());
    }

    /// An expression built at random, to be written out fully parenthesised
    /// and evaluated by hand beside the reader.
    enum Tree {
        Name(usize),
        Not(Box<Tree>),
        Bin(&'static str, Box<Tree>, Box<Tree>),
    }

    fn build(rng: &mut Rng, depth: usize) -> Tree {
        if depth == 0 || rng.below(4) == 0 {
            return Tree::Name(rng.below(5));
        }
        let (left, right) = (
            Box::new(build(rng, depth - 1)),
            Box::new(build(rng, depth - 1)),
        );
        match rng.below(5) {
            0 => Tree::Not(Box::new(build(rng, depth - 1))),
            1 => Tree::Bin("&", left, right),
            2 => Tree::Bin("|", left, right),
            _ => Tree::Bin("^", left, right),
        }
    }

    fn written(tree: &Tree) -> String {
        match tree {
            Tree::Name(n) => format!("N{n}"),
            Tree::Not(inner) => format!("(!{})", written(inner)),
            Tree::Bin(op, left, right) => format!("({} {op} {})", written(left), written(right)),
        }
    }

    fn hand(tree: &Tree, input: &[bool; 5]) -> bool {
        match tree {
            Tree::Name(n) => input[*n],
            Tree::Not(inner) => !hand(inner, input),
            Tree::Bin("&", left, right) => hand(left, input) && hand(right, input),
            Tree::Bin("|", left, right) => hand(left, input) || hand(right, input),
            Tree::Bin(.., left, right) => hand(left, input) ^ hand(right, input),
        }
    }

    #[test]
    fn random_expressions_evaluate_as_their_trees_do() -> R<()> {
        let mut rng = Rng(0x59_0000_0059);
        for _ in 0..5_000 {
            let tree = build(&mut rng, 7);
            let expr = Expr::parse(&written(&tree))?;
            for _ in 0..8 {
                let input = [
                    rng.below(2) == 1,
                    rng.below(2) == 1,
                    rng.below(2) == 1,
                    rng.below(2) == 1,
                    rng.below(2) == 1,
                ];
                let read = expr.eval(&|name| {
                    name.strip_prefix('N')
                        .and_then(|n| n.parse::<usize>().ok())
                        .map(|n| input[n])
                });
                assert_eq!(read, hand(&tree, &input), "{}", written(&tree));
            }
        }
        Ok(())
    }
}
