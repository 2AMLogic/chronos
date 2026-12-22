//! Lossless syntax tree for Liberty files.
//!
//! The tree records what a file says and where: names and values are kept as
//! the exact source text, items stay in source order, and every node carries
//! the span it covers. Nothing is interpreted here — numbers, units and escape
//! sequences stay as written, for later stages to convert.
//!
//! Grammar, from the published Liberty file syntax (Liberty User Guide and
//! Liberty Reference Manual, file-syntax chapter): a file is a sequence of
//! statements, and a statement is one of
//!
//! * a group: `name ( argument, ... ) { statement ... }`
//! * a simple attribute: `name : value ;`
//! * a complex attribute: `name ( value, ... ) ;`

use std::fmt;

/// A position in the source text.
///
/// `line` and `col` are 1-based. `col` counts characters, so a tab is one
/// column and a multibyte UTF-8 character is one column. `offset` is the byte
/// offset, for slicing the source directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
    pub offset: usize,
}

impl Pos {
    /// The first position of a file: line 1, column 1, byte 0.
    pub const START: Pos = Pos {
        line: 1,
        col: 1,
        offset: 0,
    };

    /// The position reached by reading `text` from this position.
    pub(crate) fn after(mut self, text: &str) -> Self {
        self.offset += text.len();
        for c in text.chars() {
            if c == '\n' {
                self.line += 1;
                self.col = 1;
            } else {
                self.col += 1;
            }
        }
        self
    }
}

impl fmt::Display for Pos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.col)
    }
}

/// A range of source text: `start` is inclusive, `end` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: Pos,
    pub end: Pos,
}

impl Span {
    pub const fn new(start: Pos, end: Pos) -> Span {
        Span { start, end }
    }

    /// An empty span at `pos`.
    pub const fn at(pos: Pos) -> Span {
        Span {
            start: pos,
            end: pos,
        }
    }
}

/// How a value was written in the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    /// An unquoted word: a name, a number, or a keyword such as `true`.
    Word,
    /// A double-quoted string. [`Value::text`] keeps the quotes and every
    /// escape sequence as written.
    String,
}

/// A group argument or attribute value, exactly as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Value<'a> {
    pub kind: ValueKind,
    /// The source text of the value, quotes included.
    pub text: &'a str,
    pub span: Span,
}

impl<'a> Value<'a> {
    /// [`Value::text`] without the quotes of a quoted string.
    ///
    /// Escape sequences are left as written.
    pub fn unquoted(&self) -> &'a str {
        match self.kind {
            ValueKind::Word => self.text,
            ValueKind::String => self
                .text
                .strip_prefix('"')
                .and_then(|text| text.strip_suffix('"'))
                .unwrap_or(self.text),
        }
    }
}

/// A simple attribute: `name : value ;`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr<'a> {
    pub name: &'a str,
    pub name_span: Span,
    pub value: Value<'a>,
    /// From the start of `name` to the end of the `;`.
    pub span: Span,
}

/// A complex attribute: `name ( value, value, ... ) ;`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplexAttr<'a> {
    pub name: &'a str,
    pub name_span: Span,
    pub values: Vec<Value<'a>>,
    /// From the start of `name` to the end of the `;`.
    pub span: Span,
}

/// A group: `name ( argument, ... ) { statement ... }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group<'a> {
    pub name: &'a str,
    pub name_span: Span,
    pub args: Vec<Value<'a>>,
    /// The statements of the group body, in source order.
    pub items: Vec<Item<'a>>,
    /// From the start of `name` to the end of the `}`.
    pub span: Span,
}

/// One statement of a group body or of the file's top level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item<'a> {
    Attr(Attr<'a>),
    ComplexAttr(ComplexAttr<'a>),
    Group(Group<'a>),
}

impl<'a> Item<'a> {
    /// The span of the whole statement.
    pub fn span(&self) -> Span {
        match self {
            Item::Attr(attr) => attr.span,
            Item::ComplexAttr(attr) => attr.span,
            Item::Group(group) => group.span,
        }
    }
}

/// A parsed file: its top-level statements in source order.
///
/// A well-formed library has a single `library` group here; statements that
/// some libraries write beside it, such as `define ( ... ) ;`, are kept too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File<'a> {
    pub items: Vec<Item<'a>>,
    /// The whole input, from the first byte to the end of the last.
    pub span: Span,
}

#[cfg(test)]
mod tests {
    use super::Pos;

    #[test]
    fn after_tracks_bytes_lines_and_character_columns() {
        let start = Pos {
            line: 3,
            col: 7,
            offset: 20,
        };
        assert_eq!(start.after(""), start);
        assert_eq!(
            start.after("é\t"),
            Pos {
                line: 3,
                col: 9,
                offset: 23,
            }
        );
        assert_eq!(
            start.after("é\n\n界"),
            Pos {
                line: 5,
                col: 2,
                offset: 27,
            }
        );
    }
}
