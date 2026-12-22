//! Node names after SPEF name-map expansion.

use std::borrow::Cow;

use super::Header;

/// Delimiters that distinguish pin references and bus selects from escaped
/// literal characters in a SPEF node name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NameDelimiters {
    /// The `*DELIMITER` character between an instance and a pin.
    pub pin: char,
    /// The opening and optional closing characters of `*BUS_DELIMITER`.
    pub bus: (char, Option<char>),
}

impl From<&Header> for NameDelimiters {
    fn from(header: &Header) -> Self {
        Self {
            pin: header.delimiter,
            bus: header.bus_delimiter,
        }
    }
}

/// A bus select is separate from literal delimiters in an identifier.
type BitName<'a> = (Cow<'a, str>, Option<i64>);

#[derive(PartialEq, Eq, Hash)]
pub(super) struct RcNode<'a> {
    owner: Option<BitName<'a>>,
    node: BitName<'a>,
}

impl NameDelimiters {
    /// Identify a connection or internal RC node with the same delimiter and
    /// escape rules as netlist matching. Keep malformed names distinct by
    /// their original spelling.
    pub(super) fn rc_node<'n>(&self, name: &'n str) -> Result<RcNode<'n>, &'n str> {
        let (owner, node) = match self.split_pin(name) {
            Some((owner, node)) => (Some(self.bit(owner).ok_or(name)?), node),
            None => (None, name),
        };
        Ok(RcNode {
            owner,
            node: self.bit(node).ok_or(name)?,
        })
    }

    /// The identifier and, for a bit of a bus, the index that `name` spells.
    /// `None` for a name that is empty or ends in a lone backslash.
    pub(crate) fn bit<'n>(&self, name: &'n str) -> Option<BitName<'n>> {
        match self.indexed(name) {
            Some((stem, index)) => Some((unescaped(stem)?, Some(index))),
            None => Some((unescaped(name)?, None)),
        }
    }

    /// What comes before the index of a name that ends in one, and the
    /// index: a decimal number between the bus delimiters of the header,
    /// neither of them behind a backslash.
    fn indexed<'n>(&self, name: &'n str) -> Option<(&'n str, i64)> {
        let (open, close) = self.bus;
        let body = match close {
            Some(close) => name
                .strip_suffix(close)
                .filter(|body| !ends_escaped(body))?,
            None => name,
        };
        let digits = body.bytes().rev().take_while(u8::is_ascii_digit).count();
        let unsigned = body.len() - digits;
        let start = unsigned - usize::from(body[..unsigned].ends_with('-'));
        let stem = body[..start]
            .strip_suffix(open)
            .filter(|stem| !ends_escaped(stem))?;
        Some((stem, body[start..].parse().ok()?))
    }

    /// The instance and the pin either side of the last pin delimiter of
    /// `name` that no backslash escapes.
    pub(crate) fn split_pin<'n>(&self, name: &'n str) -> Option<(&'n str, &'n str)> {
        let mut at = None;
        let mut escaped = false;
        for (offset, c) in name.char_indices() {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == self.pin {
                at = Some(offset);
            }
        }
        let at = at?;
        Some((&name[..at], &name[at + self.pin.len_utf8()..]))
    }
}

/// Whether `text` ends in a backslash that escapes what follows it: an odd
/// number of them.
fn ends_escaped(text: &str) -> bool {
    text.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}

/// `name` without the backslashes that escape its characters. `None` for a
/// name that is empty or ends in a lone backslash.
pub(crate) fn unescaped(name: &str) -> Option<Cow<'_, str>> {
    if !name.contains('\\') {
        return (!name.is_empty()).then_some(Cow::Borrowed(name));
    }
    let mut plain = String::with_capacity(name.len());
    let mut chars = name.chars();
    while let Some(c) = chars.next() {
        plain.push(if c == '\\' { chars.next()? } else { c });
    }
    Some(Cow::Owned(plain))
}
