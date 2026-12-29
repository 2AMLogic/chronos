//! The corners of the fixture corpus: the two libraries and the two
//! parasitics derived from the shared ones by scaling their numbers, and
//! the three corners every fixture is timed at.
//!
//! [`fixtures::cells`] is the `typical` corner. The `slow` and the `fast`
//! corner state the same cells with other numbers: [`scale_library`]
//! multiplies every value of a delay and a transition table, every value of
//! a constraint table and every pin capacitance of a library by its own
//! factor, and [`scale_spef`] every resistance and every capacitance of a
//! SPEF file. The structure of the cells, their pins and their arcs, is
//! untouched, so the corners share one timing topology
//! ([`chronos::sta::analyze_corners`]) and differ where a corner differs:
//! in what the cells and the wires delay, in what they load, and in what
//! the checks require.
//!
//! The derived files are committed under `fixtures/corners/` so that the
//! oracle can read them, and `tests/corners_sta.rs` checks that each is
//! what its function derives from the shared file.
//!
//! [`fixtures::cells`]: crate::fixtures::cells

use std::error::Error;
use std::path::PathBuf;

use chronos::liberty::{parse as parse_library, Item, Library};
use chronos::spef::{parse as parse_spef, Spef};
use chronos::sta::{AnalysisOptions, Corner};

use crate::fixtures::{self, Fixture};

/// The directory of the derived corner libraries and parasitics:
/// `fixtures/corners/`.
pub fn library_dir() -> PathBuf {
    fixtures::root().join("corners")
}

/// What a corner scales the numbers of a library by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LibraryScale {
    /// Multiplies every value of a `cell_rise`, `cell_fall`,
    /// `rise_transition` and `fall_transition` table.
    pub delay: f64,
    /// Multiplies every value of a `rise_constraint` and a
    /// `fall_constraint` table.
    pub constraint: f64,
    /// Multiplies the `capacitance`, `rise_capacitance` and
    /// `fall_capacitance` of every pin.
    pub capacitance: f64,
}

/// What a corner scales the numbers of a SPEF file by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpefScale {
    /// Multiplies every resistance.
    pub resistance: f64,
    /// Multiplies every capacitance, the total of a net included.
    pub capacitance: f64,
}

/// One of the corners a fixture is timed at: the factors its files derive
/// from the shared ones by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FixtureCorner {
    /// The name of the corner.
    pub name: &'static str,
    /// The library of the corner: the shared one for `typical`, else a
    /// derived one.
    pub library: Option<LibraryScale>,
    /// The parasitics of the corner: the fixture's own for `typical`, else a
    /// derived one.
    pub parasitics: Option<SpefScale>,
}

/// The `typical` corner: the shared library and the fixture's own SPEF file.
pub const TYPICAL: FixtureCorner = FixtureCorner {
    name: "typical",
    library: None,
    parasitics: None,
};

/// The `slow` corner: delay and transition tables at 125 %, constraint
/// tables at 120 % and pin capacitances at 110 % of the shared library;
/// resistances at 120 % and capacitances at 110 % of the fixture's SPEF
/// file.
pub const SLOW: FixtureCorner = FixtureCorner {
    name: "slow",
    library: Some(LibraryScale {
        delay: 1.25,
        constraint: 1.2,
        capacitance: 1.1,
    }),
    parasitics: Some(SpefScale {
        resistance: 1.2,
        capacitance: 1.1,
    }),
};

/// The `fast` corner: delay, transition and constraint tables at 80 % and
/// pin capacitances at 90 % of the shared library; resistances at 80 % and
/// capacitances at 90 % of the fixture's SPEF file.
pub const FAST: FixtureCorner = FixtureCorner {
    name: "fast",
    library: Some(LibraryScale {
        delay: 0.8,
        constraint: 0.8,
        capacitance: 0.9,
    }),
    parasitics: Some(SpefScale {
        resistance: 0.8,
        capacitance: 0.9,
    }),
};

/// Every corner of the corpus, in the order the tests time them.
pub const ALL: [FixtureCorner; 3] = [TYPICAL, SLOW, FAST];

impl FixtureCorner {
    /// The path of the corner's library: the shared one for `typical`, else
    /// `fixtures/corners/chronos_test_stdcells.<name>.lib`.
    pub fn library_path(&self) -> PathBuf {
        if self.library.is_none() {
            return fixtures::cells();
        }
        library_dir().join(format!(
            "{}.{}.lib",
            fixtures::CELLS.trim_end_matches(".lib"),
            self.name
        ))
    }

    /// The path of the corner's parasitics for a fixture with a SPEF file:
    /// the fixture's own for `typical`, else
    /// `fixtures/corners/<fixture>.<name>.spef`. `None` for a fixture
    /// without parasitics.
    pub fn spef_path(&self, fixture: &Fixture) -> Option<PathBuf> {
        if !fixture.parasitics {
            return None;
        }
        Some(if self.parasitics.is_none() {
            fixture.spef().expect("a fixture with parasitics")
        } else {
            library_dir().join(format!("{}.{}.spef", fixture.name, self.name))
        })
    }

    /// The text of the corner's library as its function derives it from
    /// the shared one: the shared text for `typical`.
    pub fn library_text(&self) -> Result<String, Box<dyn Error>> {
        let shared = std::fs::read_to_string(fixtures::cells())?;
        let Some(scale) = self.library else {
            return Ok(shared);
        };
        let name = self.library_path();
        let name = name
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(self.name);
        let note = format!(
            "/* {name}\n *\n * Derived from ../{shared} by `chronos_harness::corners::scale_library`,\n * which `tests/corners_sta.rs` runs again to check this file: every value of a\n * delay and a transition table is {delay}, every value of a constraint table\n * is {constraint}, and every pin capacitance is {capacitance} of the shared\n * library's. The cells, their pins and their arcs are the shared library's;\n * the coefficients in the comments below are its own, not this corner's.\n */\n",
            shared = fixtures::CELLS,
            delay = percent(scale.delay),
            constraint = percent(scale.constraint),
            capacitance = percent(scale.capacitance),
        );
        Ok(format!("{note}{}", scale_library(&shared, scale)?))
    }

    /// The text of the corner's parasitics of `fixture` as its function
    /// derives them from the fixture's own file.
    pub fn spef_text(&self, fixture: &Fixture) -> Result<Option<String>, Box<dyn Error>> {
        let Some(path) = fixture.spef() else {
            return Ok(None);
        };
        let shared_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(fixture.name)
            .to_owned();
        let shared = std::fs::read_to_string(path)?;
        let Some(scale) = self.parasitics else {
            return Ok(Some(shared));
        };
        let name = format!("{}.{}.spef", fixture.name, self.name);
        let note = format!(
            "// {name}\n//\n// Derived from ../{shared_name} by `chronos_harness::corners::scale_spef`,\n// which `tests/corners_sta.rs` runs again to check this file: every resistance\n// is {resistance} and every capacitance is {capacitance} of the shared file's.\n// The comments below describe the shared file's numbers.\n\n",
            resistance = percent(scale.resistance),
            capacitance = percent(scale.capacitance),
        );
        Ok(Some(format!("{note}{}", scale_spef(&shared, scale)?)))
    }
}

/// A corner of a fixture loaded for `chronos::sta`: its library parsed and
/// its parasitics, if the fixture has any.
#[derive(Debug, Clone)]
pub struct LoadedCorner {
    /// The name of the corner.
    pub name: String,
    /// The library, in canonical units.
    pub library: Library,
    /// The parasitics, for a fixture with a SPEF file.
    pub spef: Option<Spef>,
    /// The options of the analysis: the defaults, with the slew thresholds
    /// of the library.
    pub options: AnalysisOptions,
}

impl LoadedCorner {
    /// Loads `corner` of `fixture` from its committed files.
    pub fn load(corner: &FixtureCorner, fixture: &Fixture) -> Result<Self, Box<dyn Error>> {
        let source = std::fs::read_to_string(corner.library_path())?;
        let spef = match corner.spef_path(fixture) {
            Some(path) => Some(parse_spef(&std::fs::read_to_string(path)?)?),
            None => None,
        };
        let library = Library::from_ast(&parse_library(&source)?)?;
        let options = AnalysisOptions {
            slew_thresholds: library.slew_thresholds,
            ..AnalysisOptions::default()
        };
        Ok(Self {
            name: corner.name.to_owned(),
            library,
            spef,
            options,
        })
    }

    /// The corner as [`chronos::sta::analyze_corners`] takes it.
    pub fn corner(&self) -> Corner<'_> {
        Corner {
            name: self.name.clone(),
            library: &self.library,
            spef: self.spef.as_ref(),
            options: self.options,
        }
    }
}

/// Every corner of the corpus loaded for `fixture`, in the order of
/// [`ALL`].
pub fn load(fixture: &Fixture) -> Result<Vec<LoadedCorner>, Box<dyn Error>> {
    ALL.iter()
        .map(|corner| LoadedCorner::load(corner, fixture))
        .collect()
}

/// `source`, a Liberty library, with every value of a delay and a
/// transition table, of a constraint table and every pin capacitance
/// multiplied by the factor of `scale`. Everything else, the indices of the
/// tables included, is as written: the file keeps its comments and its
/// layout, and a scaled number is written with at most six decimals.
pub fn scale_library(source: &str, scale: LibraryScale) -> Result<String, Box<dyn Error>> {
    let mut edits = Vec::new();
    scale_items(&parse_library(source)?.items, scale, &mut edits)?;
    Ok(apply(source, &mut edits))
}

fn scale_items<'a>(
    items: &[Item<'a>],
    scale: LibraryScale,
    edits: &mut Vec<(usize, usize, String)>,
) -> Result<(), Box<dyn Error>> {
    for item in items {
        match item {
            Item::Group(group) => match group.name {
                "library" | "cell" | "pin" | "timing" => {
                    scale_items(&group.items, scale, edits)?;
                }
                "cell_rise" | "cell_fall" | "rise_transition" | "fall_transition" => {
                    scale_values(&group.items, scale.delay, edits)?;
                }
                "rise_constraint" | "fall_constraint" => {
                    scale_values(&group.items, scale.constraint, edits)?;
                }
                _ => {}
            },
            Item::Attr(attr)
                if matches!(
                    attr.name,
                    "capacitance" | "rise_capacitance" | "fall_capacitance"
                ) =>
            {
                edits.push((
                    attr.value.span.start.offset,
                    attr.value.span.end.offset,
                    scaled(attr.value.unquoted().trim(), scale.capacitance)?,
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

fn scale_values(
    items: &[Item<'_>],
    factor: f64,
    edits: &mut Vec<(usize, usize, String)>,
) -> Result<(), Box<dyn Error>> {
    for item in items {
        let Item::ComplexAttr(attr) = item else {
            continue;
        };
        if attr.name != "values" {
            continue;
        }
        for value in &attr.values {
            edits.push((
                value.span.start.offset,
                value.span.end.offset,
                scale_row(value.text, factor)?,
            ));
        }
    }
    Ok(())
}

/// The `values` row `text`, quotes included, with each of its numbers
/// multiplied by `factor`. As the Liberty reader has it, commas, white space
/// and a `\` that ends its line separate the numbers; they are kept.
fn scale_row(text: &str, factor: f64) -> Result<String, Box<dyn Error>> {
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let continuation = c == '\\' && matches!(chars.peek(), Some((_, '\n' | '\r')));
        if c == ',' || c == '"' || c.is_whitespace() || continuation {
            if start < at {
                out.push_str(&scaled(&text[start..at], factor)?);
            }
            out.push(c);
            start = at + c.len_utf8();
        }
    }
    if start < text.len() {
        out.push_str(&scaled(&text[start..], factor)?);
    }
    Ok(out)
}

/// The number `text` multiplied by `factor`.
fn scaled(text: &str, factor: f64) -> Result<String, Box<dyn Error>> {
    let value = text
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("cannot scale {text:?}: not a finite number"))?;
    Ok(number(value * factor))
}

/// `source`, a SPEF file, with every resistance and every capacitance
/// multiplied by the factors of `scale`: the values of the `*CAP` and `*RES`
/// records of each net, and the total capacitance on its `*D_NET` line.
/// The rest of the file is as written.
pub fn scale_spef(source: &str, scale: SpefScale) -> Result<String, Box<dyn Error>> {
    // The reader refuses a value it cannot read, so none is left unscaled.
    parse_spef(source)?;
    let mut edits = Vec::new();
    let mut factor = None;
    for record in spef_records(source) {
        let Some(&(start, key)) = record.first() else {
            continue;
        };
        let factor = match key {
            "*CAP" => {
                factor = Some(scale.capacitance);
                continue;
            }
            "*RES" => {
                factor = Some(scale.resistance);
                continue;
            }
            "*D_NET" => scale.capacitance,
            _ if key.bytes().all(|b| b.is_ascii_digit()) => match factor {
                Some(factor) => factor,
                None => continue,
            },
            _ => {
                if key.starts_with('*') {
                    factor = None;
                }
                continue;
            }
        };
        let &(at, value) = record
            .last()
            .filter(|_| record.len() > 1)
            .ok_or_else(|| format!("a record without a value at byte {start}"))?;
        edits.push((at, at + value.len(), scaled(value, factor)?));
    }
    Ok(apply(source, &mut edits))
}

/// The words of each record of a SPEF file, each with the byte offset of
/// its contents, which for a quoted word are what its quotes hold; comments
/// are left out. As the SPEF reader has it, a record ends at the end of
/// its line, or at a `/* */` comment that runs on to another.
fn spef_records(source: &str) -> Vec<Vec<(usize, &str)>> {
    let bytes = source.as_bytes();
    let mut records = vec![Vec::new()];
    let mut at = 0;
    while at < bytes.len() {
        let rest = &source[at..];
        if rest.starts_with("//") {
            at += rest.find('\n').unwrap_or(rest.len());
        } else if rest.starts_with("/*") {
            let end = rest.find("*/").map_or(rest.len(), |end| end + 2);
            if rest[..end].contains('\n') {
                records.push(Vec::new());
            }
            at += end;
        } else if bytes[at] == b'\n' || bytes[at] == b'\r' {
            records.push(Vec::new());
            at += 1;
        } else if bytes[at].is_ascii_whitespace() {
            at += 1;
        } else {
            let start = at;
            let quoted = bytes[at] == b'"';
            at += usize::from(quoted);
            while at < bytes.len() {
                let byte = bytes[at];
                if byte == b'\n'
                    || byte == b'\r'
                    || (quoted && byte == b'"')
                    || (!quoted && byte.is_ascii_whitespace())
                {
                    break;
                }
                // A backslash takes the next byte with it, but not the end of
                // its line.
                let escaped = byte == b'\\'
                    && bytes
                        .get(at + 1)
                        .is_some_and(|&next| next != b'\n' && next != b'\r');
                at += if escaped { 2 } else { 1 };
            }
            let content = start + usize::from(quoted);
            let end = at.min(bytes.len());
            at = (end + usize::from(quoted)).min(bytes.len());
            if let Some(record) = records.last_mut() {
                record.push((content, &source[content..end]));
            }
        }
    }
    records
}

/// A factor of the shared file's numbers as a percentage, `125 %`.
fn percent(factor: f64) -> String {
    format!("{} %", (factor * 100.0).round())
}

/// `value` with at most six decimals and no trailing zero.
fn number(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.contains('.') {
        text.to_owned()
    } else {
        format!("{text}.0")
    }
}

/// `source` with each edit, a byte range replaced by a text, applied; the
/// edits are sorted by their start.
fn apply(source: &str, edits: &mut [(usize, usize, String)]) -> String {
    edits.sort_by_key(|&(start, _, _)| start);
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    for &(start, end, ref text) in edits.iter() {
        out.push_str(&source[at..start]);
        out.push_str(text);
        at = end;
    }
    out.push_str(&source[at..]);
    out
}

/// Whether the committed derived library of `corner` is what
/// [`scale_library`] derives from the shared one: the two texts compared
/// line by line, with the first differing line in the error.
pub fn check_library(corner: &FixtureCorner) -> Result<(), String> {
    let derived = corner
        .library_text()
        .map_err(|error| format!("{}: {error}", corner.name))?;
    let path = corner.library_path();
    let committed =
        std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    compare_lines(&derived, &committed).map_err(|line| {
        format!(
            "{} differs from its derivation at line {line}",
            path.display()
        )
    })
}

/// Whether the committed derived parasitics of `corner` for `fixture` are
/// what [`scale_spef`] derives from the fixture's own.
pub fn check_spef(corner: &FixtureCorner, fixture: &Fixture) -> Result<(), String> {
    let Some(derived) = corner
        .spef_text(fixture)
        .map_err(|error| format!("{}: {error}", corner.name))?
    else {
        return Ok(());
    };
    let path = corner
        .spef_path(fixture)
        .expect("a fixture with parasitics");
    let committed =
        std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    compare_lines(&derived, &committed).map_err(|line| {
        format!(
            "{} differs from its derivation at line {line}",
            path.display()
        )
    })
}

/// The first line at which two texts differ, by content, ignoring the
/// trailing newline of a file.
fn compare_lines(a: &str, b: &str) -> Result<(), usize> {
    let mut left = a.lines();
    let mut right = b.lines();
    let mut line = 1;
    loop {
        match (left.next(), right.next()) {
            (Some(x), Some(y)) if x == y => line += 1,
            (None, None) => return Ok(()),
            _ => return Err(line),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::compare_lines;

    use super::{parse_spef, scale_row, scale_spef, SpefScale, SLOW};
    use std::error::Error;

    #[test]
    fn numbers_are_scaled_however_they_are_separated() {
        assert_eq!(
            scale_row("\"22.8 38.0,4.0, \\\n 2.0\"", 2.0).unwrap(),
            "\"45.6 76.0,8.0, \\\n 4.0\""
        );
        assert!(scale_row("\"22.8 x\"", 2.0).is_err());
    }

    #[test]
    fn quoted_spef_words_are_scaled_as_the_reader_reads_them() -> Result<(), Box<dyn Error>> {
        let fixture = crate::fixtures::by_name("rc_pipeline").unwrap();
        let plain = std::fs::read_to_string(fixture.spef().unwrap())?;
        for (word, quoted) in [
            ("*D_NET *1 4.5", "*D_NET *1 \"4.5\""),
            ("1 *1:1 2", "\"1\" *1:1 2"),
            ("1 *1:1 2", "1 *1:1 \"2\""),
            ("1 ckbuf:Z *1:1 0.5", "\"1\" ckbuf:Z *1:1 0.5"),
            ("1 ckbuf:Z *1:1 0.5", "1 ckbuf:Z *1:1 \"0.5\""),
        ] {
            let source = plain.replacen(word, quoted, 1);
            assert_ne!(source, plain);
            let slow = scale_spef(&source, SLOW.parasitics.unwrap())?;
            assert_eq!(
                parse_spef(&slow)?,
                parse_spef(&scale_spef(&plain, SLOW.parasitics.unwrap())?)?,
                "{quoted}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_comment_is_not_taken_for_a_spef_value() {
        let fixture = crate::fixtures::by_name("rc_pipeline").unwrap();
        let source = std::fs::read_to_string(fixture.spef().unwrap()).unwrap();
        let scale = SpefScale {
            resistance: 2.0,
            capacitance: 1.0,
        };
        let plain = scale_spef(&source, scale).unwrap();
        let resistor = source
            .lines()
            .skip_while(|line| line.trim() != "*RES")
            .nth(1)
            .unwrap();
        for comment in [" // resistor 1", " /* 1 */"] {
            let commented = source.replacen(resistor, &format!("{resistor}{comment}"), 1);
            let scaled = scale_spef(&commented, scale).unwrap();
            assert_eq!(scaled.replacen(comment, "", 1), plain);
        }
    }

    #[test]
    fn fixture_comparison_reports_the_first_missing_or_different_line() {
        assert_eq!(compare_lines("one\ntwo\n", "one\n"), Err(2));
        assert_eq!(compare_lines("one\n", "one\ntwo\n"), Err(2));
        assert_eq!(compare_lines("", "\n"), Err(1));
        assert_eq!(compare_lines("one", "two"), Err(1));
        assert_eq!(compare_lines("one\n", "one"), Ok(()));
    }
}
