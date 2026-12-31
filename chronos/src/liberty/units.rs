//! Units of a Liberty library, as scale factors to the units `chronos` keeps
//! numbers in.
//!
//! The canonical units are the picosecond, the femtofarad, the volt, the
//! ampere, the ohm, the watt and the femtojoule. The format documents six
//! library-level unit attributes (Liberty User Guide, library group, unit
//! attributes): `time_unit`, `voltage_unit`, `current_unit` and
//! `leakage_power_unit` are strings such as `"1ns"`, and
//! `capacitive_load_unit` and `pulling_resistance_unit` are a number and a
//! unit, as in `( 1.0, pf )`. Both spellings are read for each, and every
//! quantity accepts the unit of any of them in either spelling. No attribute
//! gives the unit of an energy: [`Units::energy`] derives it from two of
//! them.
//!
//! A unit is an SI prefix and a base name: `f`, `p`, `n`, `u`, `m`, `k` or
//! `meg` before `s` or `sec`, `f` or `farad`, `v` or `volt`, `a` or `amp`,
//! `ohm`, or `w` or `watt`, each with or without the prefix. Matching ignores
//! case, and `µ` reads as `u`. A number may carry the format's own
//! multipliers, as in `( 1k, ohm )` and `( 1meg, ohm )`. Anything else is not a
//! unit, and the caller reports it with its source span.
//!
//! Scaling a number is exact for the units libraries use. `"1ns"`,
//! `"10ps"`, `( 1.0, pf )` and `( 100, ff )` all give a scale that is a power
//! of ten, and such a scale moves the decimal point of the number's digits:
//! `0.0388` in a `1ns` library is read as `388 / 10`, which is the nearest
//! double to `38.8`. Rounding `0.0388` first and multiplying by
//! `1e-9 / 1e-12` gives `38.800000000000004`.

/// What a number in a library measures, which decides the unit it is written
/// in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantity {
    /// Time: transitions, delays and constraints.
    Time,
    /// Capacitance: pin and net loads.
    Capacitance,
    /// Voltage.
    Voltage,
    /// Current.
    Current,
    /// Resistance.
    Resistance,
    /// Power.
    Power,
    /// A ratio of two like quantities, such as the `normalized_voltage` axis
    /// of a template: it is written in no unit, and no library unit scales
    /// it.
    Dimensionless,
}

/// How many canonical units one unit of a library holds: `mantissa × 10^exponent`.
///
/// A scale that is a power of ten has a mantissa of 1, whatever the way it
/// was written: `"1ns"`, `"10ps"` and `( 1000, ps )` are all `1 × 10^3` to
/// the picosecond.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    mantissa: f64,
    exponent: i32,
}

/// The units of a library: one [`Scale`] per [`Quantity`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Units {
    /// Time, to picoseconds.
    pub time: Scale,
    /// Capacitance, to femtofarads.
    pub capacitance: Scale,
    /// Voltage, to volts.
    pub voltage: Scale,
    /// Current, to amperes.
    pub current: Scale,
    /// Resistance, to ohms.
    pub resistance: Scale,
    /// Power, to watts.
    pub power: Scale,
}

impl Units {
    /// The scale of `quantity`.
    pub fn scale(self, quantity: Quantity) -> Scale {
        match quantity {
            Quantity::Time => self.time,
            Quantity::Capacitance => self.capacitance,
            Quantity::Voltage => self.voltage,
            Quantity::Current => self.current,
            Quantity::Resistance => self.resistance,
            Quantity::Power => self.power,
            Quantity::Dimensionless => Scale::IDENTITY,
        }
    }

    /// The scale of the values of an `internal_power` table, to femtojoules.
    ///
    /// Such a value is the energy one transition consumes inside the cell.
    /// The Liberty User Guide (Vol. 1, ch. 8, "Defining Internal Power
    /// Groups") derives its unit from `capacitive_load_unit` × `voltage_unit`².
    /// Dimensionally, 1 F × (1 V)² = 1 J, so the guide's example of 1 fF
    /// and 1 V gives 1 fJ per transition.
    pub fn energy(self) -> Scale {
        Scale {
            mantissa: self.voltage.mantissa * self.voltage.mantissa * self.capacitance.mantissa,
            exponent: self
                .voltage
                .exponent
                .saturating_mul(2)
                .saturating_add(self.capacitance.exponent),
        }
    }
}

/// Which part of a unit written as a number and a unit could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnitPart {
    /// The number is not a positive decimal number.
    Number,
    /// The unit is not a unit of the quantity.
    Unit,
}

impl Scale {
    pub(super) const IDENTITY: Self = Self {
        mantissa: 1.0,
        exponent: 0,
    };

    /// The factor a number in library units is multiplied by to be in
    /// canonical units. Infinite when the scale overflows, which
    /// [`Library::from_ast`](crate::liberty::Library::from_ast) rules out.
    pub fn factor(self) -> f64 {
        times_power_of_ten(self.mantissa, self.exponent).unwrap_or(f64::INFINITY)
    }

    /// `text`, a decimal number in library units, in canonical units.
    ///
    /// `None` when `text` is not a decimal number, when it is `inf` or `NaN`,
    /// or when the result is not finite.
    pub(crate) fn apply(self, text: &str) -> Option<f64> {
        match decimal(text) {
            Some(number) => self.exact(number),
            None => self.inexact(text),
        }
    }

    /// Scales a number that was read as exact digits: one correct rounding.
    fn exact(self, number: Decimal) -> Option<f64> {
        let exponent = number.exponent.checked_add(self.exponent)?;
        let value = shift(number.significand, exponent)? * self.mantissa;
        finite(if number.negative { -value } else { value })
    }

    /// Scales a number with more digits than [`Decimal`] keeps, or with an
    /// exponent that does not fit: parsed by the standard library, then
    /// multiplied, which rounds twice.
    fn inexact(self, text: &str) -> Option<f64> {
        let value: f64 = text.parse().ok()?;
        finite(value * self.factor())
    }
}

/// The scale of a unit written as one string: `1ns`, `10ps`, or `ns` with
/// the number left out, which is a unit of one.
pub(crate) fn parse(text: &str, quantity: Quantity) -> Option<Scale> {
    let (number, unit) = match scan(text) {
        Some((number, end)) if end > 0 => (number, text.get(end..)?),
        _ => (ONE, text),
    };
    scaled(
        number,
        unit_exponent(unit, quantity.base_units())?,
        quantity.canonical_exponent(),
    )
}

/// The number 1, for a unit string that gives no number.
const ONE: Decimal = Decimal {
    negative: false,
    significand: 1,
    exponent: 0,
};

/// The scale of a unit written as a number and a unit: the `1.0` and `pf` of
/// `capacitive_load_unit ( 1.0, pf )`.
pub(crate) fn pair(number: &str, unit: &str, quantity: Quantity) -> Result<Scale, UnitPart> {
    pair_in(
        number,
        unit,
        quantity.base_units(),
        quantity.canonical_exponent(),
    )
}

/// The SPEF inductance header, in henries. Liberty has no inductance attribute.
pub(crate) fn inductance_pair(number: &str, unit: &str) -> Result<Scale, UnitPart> {
    pair_in(number, unit, &["h", "henry"], 0)
}

fn pair_in(number: &str, unit: &str, bases: &[&str], canonical: i32) -> Result<Scale, UnitPart> {
    let number = decimal(number).ok_or(UnitPart::Number)?;
    let unit = unit_exponent(unit, bases).ok_or(UnitPart::Unit)?;
    scaled(number, unit, canonical).ok_or(UnitPart::Number)
}

/// The scale of `number` of a unit that stands for the power of ten `unit`,
/// to the canonical unit. `None` for a number that is not
/// positive or a scale that is zero or not finite.
fn scaled(number: Decimal, unit: i32, canonical: i32) -> Option<Scale> {
    if number.negative {
        return None;
    }
    let unit = unit.checked_sub(canonical)?;
    let scale = match factors_of_ten(number.significand) {
        Some(factors) => Scale {
            mantissa: 1.0,
            exponent: unit.checked_add(number.exponent)?.checked_add(factors)?,
        },
        None => Scale {
            mantissa: shift(number.significand, number.exponent)?,
            exponent: unit,
        },
    };
    let factor = scale.factor();
    (scale.mantissa > 0.0 && factor.is_finite() && factor > 0.0).then_some(scale)
}

impl Quantity {
    /// The names of the base unit, the one without a prefix.
    fn base_units(self) -> &'static [&'static str] {
        match self {
            Self::Time => &["s", "sec"],
            Self::Capacitance => &["f", "farad"],
            Self::Voltage => &["v", "volt"],
            Self::Current => &["a", "amp"],
            Self::Resistance => &["ohm"],
            Self::Power => &["w", "watt"],
            // No unit attribute states it, so no unit names it.
            Self::Dimensionless => &[],
        }
    }

    /// The power of ten of the canonical unit relative to the base unit.
    fn canonical_exponent(self) -> i32 {
        match self {
            Self::Time => -12,
            Self::Capacitance => -15,
            _ => 0,
        }
    }
}

/// The prefixes a unit may start with and the power of ten each stands for.
/// `meg` comes first, so that it is read before the `m` of `milli`.
const PREFIXES: [(&str, i32); 7] = [
    ("meg", 6),
    ("f", -15),
    ("p", -12),
    ("n", -9),
    ("u", -6),
    ("m", -3),
    ("k", 3),
];

/// The power of ten that `unit`, the unit part of a unit of `quantity`, stands
/// for relative to the base unit.
fn unit_exponent(unit: &str, bases: &[&str]) -> Option<i32> {
    let unit: String = unit
        .chars()
        .map(|c| match c {
            '\u{b5}' | '\u{3bc}' => 'u',
            c => c.to_ascii_lowercase(),
        })
        .collect();
    let unit = unit.as_str();
    if bases.contains(&unit) {
        return Some(0);
    }
    PREFIXES.iter().find_map(|(prefix, exponent)| {
        bases
            .contains(&unit.strip_prefix(prefix)?)
            .then_some(*exponent)
    })
}

/// A decimal number kept as its exact digits: `negative` times
/// `significand × 10^exponent`. `0.0388` is `388 × 10^-4`.
struct Decimal {
    negative: bool,
    significand: u64,
    exponent: i32,
}

/// `text` as a [`Decimal`], if all of it is one.
fn decimal(text: &str) -> Option<Decimal> {
    scan(text)
        .filter(|(_, end)| *end == text.len())
        .map(|(number, _)| number)
}

/// Sum decimal times multiplied by integer cycle counts, rounding to ps
/// once at the end. Reuse each finite input's shortest round-trip digits:
/// decimal shifts that cancel a period must still cancel after conversion
/// to the public `f64` clock model. A common exponent also lets a large
/// cycle count cancel without losing the low digits of a smaller term.
pub(crate) fn decimal_time_sum(terms: &[(f64, u32)]) -> f64 {
    use std::collections::BTreeMap;

    let mut columns = BTreeMap::<i32, i128>::new();
    for &(value, cycles) in terms {
        if cycles == 0 || value == 0.0 {
            continue;
        }
        let Some(number) = decimal(&format!("{value:e}")) else {
            return f64::NAN;
        };
        let term = i128::from(number.significand) * i128::from(cycles);
        *columns.entry(number.exponent).or_default() += if number.negative { -term } else { term };
    }
    let Some((&low, _)) = columns.first_key_value() else {
        return 0.0;
    };
    let high = *columns.last_key_value().unwrap().0;
    // Carry from the least significant decimal place. A negative final
    // carry means the whole sum is negative: write its magnitude instead.
    let mut digits = Vec::new();
    let mut magnitude = |sign: i128| {
        digits.clear();
        let mut carry: i128 = 0;
        for place in low..=high {
            carry += sign * columns.get(&place).copied().unwrap_or_default();
            digits.push(char::from(b'0' + carry.rem_euclid(10) as u8));
            carry = carry.div_euclid(10);
        }
        carry
    };
    let carry = magnitude(1);
    let (sign, leading) = if carry < 0 {
        ("-", magnitude(-1))
    } else {
        ("", carry)
    };
    let tail: String = digits.into_iter().rev().collect();
    format!("{sign}{leading}{tail}e{low}")
        .parse()
        .expect("decimal time")
}

/// The [`Decimal`] that starts `text`, and how many bytes it takes. `None`
/// when the text does not start with a number, or when the number has more
/// than 19 digits or an exponent that does not fit an `i32`.
fn scan(text: &str) -> Option<(Decimal, usize)> {
    let bytes = text.as_bytes();
    let mut at = 0;
    let negative = match bytes.first() {
        Some(b'-') => {
            at = 1;
            true
        }
        Some(b'+') => {
            at = 1;
            false
        }
        _ => false,
    };
    let (mut significand, mut places, mut digits) = (0u64, 0i32, 0u32);
    while let Some(digit) = digit_at(bytes, at) {
        significand = significand.checked_mul(10)?.checked_add(u64::from(digit))?;
        at += 1;
        digits += 1;
    }
    if bytes.get(at) == Some(&b'.') {
        at += 1;
        while let Some(digit) = digit_at(bytes, at) {
            significand = significand.checked_mul(10)?.checked_add(u64::from(digit))?;
            at += 1;
            digits += 1;
            places += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    let mut exponent = -places;
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        exponent = exponent.checked_add(signed_exponent(bytes, &mut at)?)?;
    }
    if bytes
        .get(at..at + 3)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b"meg"))
    {
        exponent = exponent.checked_add(6)?;
        at += 3;
    } else if bytes
        .get(at)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(&b'k'))
    {
        exponent = exponent.checked_add(3)?;
        at += 1;
    }
    Some((
        Decimal {
            negative,
            significand,
            exponent,
        },
        at,
    ))
}

/// The exponent that follows the `e` of `text` at `at`, leaving `at` just
/// past it. An `e` that no digit follows is not an exponent and is left alone.
fn signed_exponent(text: &[u8], at: &mut usize) -> Option<i32> {
    let mut after = *at + 1;
    let negative = match text.get(after) {
        Some(b'-') => {
            after += 1;
            true
        }
        Some(b'+') => {
            after += 1;
            false
        }
        _ => false,
    };
    let mut magnitude: i32 = 0;
    let mut digits = 0;
    while let Some(digit) = digit_at(text, after) {
        magnitude = magnitude.checked_mul(10)?.checked_add(i32::from(digit))?;
        after += 1;
        digits += 1;
    }
    if digits == 0 {
        return Some(0);
    }
    *at = after;
    Some(if negative { -magnitude } else { magnitude })
}

/// The value of the digit at byte `at` of `bytes`, if there is one.
fn digit_at(bytes: &[u8], at: usize) -> Option<u8> {
    match bytes.get(at) {
        Some(digit @ b'0'..=b'9') => Some(digit - b'0'),
        _ => None,
    }
}

/// Round `significand × 10^exponent` once. Reject overflow and a nonzero
/// decimal that underflows to zero.
fn shift(significand: u64, exponent: i32) -> Option<f64> {
    if significand == 0 {
        return Some(0.0);
    }
    // Use native arithmetic when both operands are exactly representable.
    if significand <= 1 << 53 && exponent.unsigned_abs() < POW10.len() as u32 {
        return times_power_of_ten(significand as f64, exponent);
    }
    let value: f64 = format!("{significand}e{exponent}").parse().ok()?;
    (value.is_finite() && value != 0.0).then_some(value)
}

/// `value × 10^exponent`: one rounding while `10^exponent` is exact, which is
/// up to `10^22`. A negative exponent divides by the positive power, because
/// the reciprocal of a power of ten is not exact and `388 / 0.1` is `3880`.
/// `None` when the result is not finite or the exponent is out of reach.
fn times_power_of_ten(value: f64, exponent: i32) -> Option<f64> {
    let magnitude = usize::try_from(exponent.unsigned_abs()).ok()?;
    let power = match POW10.get(magnitude) {
        Some(power) => *power,
        None if magnitude <= 308 => 10f64.powi(i32::try_from(magnitude).ok()?),
        None => return None,
    };
    finite(if exponent < 0 {
        value / power
    } else {
        value * power
    })
}

/// `10^n` for `n` from 0 to 22. Each is exact in `f64`: `10^22` is the
/// largest power of ten whose factor `5^n` fits the significand's 53 bits.
const POW10: [f64; 23] = [
    1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];

/// How many factors of ten `significand` holds, if it is a power of ten.
fn factors_of_ten(mut significand: u64) -> Option<i32> {
    if significand == 0 {
        return None;
    }
    let mut factors = 0;
    while significand.is_multiple_of(10) {
        significand /= 10;
        factors += 1;
    }
    (significand == 1).then_some(factors)
}

/// `value` if it is finite.
fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Quantity::{Capacitance, Current, Power, Resistance, Time, Voltage};

    fn unit(text: &str, quantity: Quantity) -> Scale {
        parse(text, quantity).unwrap_or_else(|| panic!("{text:?} is not a {quantity:?} unit"))
    }

    fn pair_unit(number: &str, unit: &str, quantity: Quantity) -> Scale {
        pair(number, unit, quantity).unwrap_or_else(|part| {
            panic!("({number:?}, {unit:?}) is not a {quantity:?} unit: {part:?}")
        })
    }

    /// `text`, a non-negative decimal number without an exponent, times
    /// `10^places`, with the decimal point moved in the digits and the result
    /// parsed by the standard library, which rounds correctly, once. An
    /// independent oracle for what a power-of-ten scale must give.
    fn moved(text: &str, places: i32) -> f64 {
        let (whole, fraction) = text.split_once('.').expect("a decimal point");
        let digits = format!("{whole}{fraction}");
        let point = whole.len() as i64 + i64::from(places);
        let shifted = if point <= 0 {
            format!("0.{}{digits}", "0".repeat(-point as usize))
        } else if point as usize >= digits.len() {
            format!("{digits}{}.0", "0".repeat(point as usize - digits.len()))
        } else {
            format!(
                "{}.{}",
                &digits[..point as usize],
                &digits[point as usize..]
            )
        };
        shifted.parse().expect("a number")
    }

    #[test]
    fn a_unit_is_a_power_of_ten_of_its_canonical_unit() {
        for (text, factor) in [
            ("1fs", 0.001),
            ("10fs", 0.01),
            ("100fs", 0.1),
            ("1ps", 1.0),
            ("10ps", 10.0),
            ("100ps", 100.0),
            ("1ns", 1000.0),
            ("10ns", 10000.0),
            ("1us", 1e6),
            ("1ms", 1e9),
            ("1s", 1e12),
            ("1sec", 1e12),
            ("1ksec", 1e15),
        ] {
            assert_eq!(unit(text, Time).factor(), factor, "{text}");
        }
        for (number, name, factor) in [
            ("1", "ff", 1.0),
            ("10", "ff", 10.0),
            ("100", "ff", 100.0),
            ("1000", "ff", 1000.0),
            ("1", "pf", 1000.0),
            ("1", "nf", 1e6),
            ("1", "uf", 1e9),
            ("1", "farad", 1e15),
            ("1.0", "pF", 1000.0),
            ("0.001", "pf", 1.0),
        ] {
            assert_eq!(
                pair_unit(number, name, Capacitance).factor(),
                factor,
                "({number}, {name})"
            );
        }
        for (text, factor) in [
            ("1mV", 0.001),
            ("1V", 1.0),
            ("1kV", 1000.0),
            ("1uA", 1e-6),
            ("1mA", 0.001),
            ("1A", 1.0),
            ("1ohm", 1.0),
            ("1kohm", 1000.0),
            ("1megohm", 1e6),
            ("1nW", 1e-9),
            ("1pW", 1e-12),
            ("1mW", 1e-3),
            ("1W", 1.0),
        ] {
            assert_eq!(scale(text).factor(), factor, "{text}");
        }
        // A unit string may leave its number out: the unit is of one.
        for (text, factor) in [
            ("nW", 1e-9),
            ("pW", 1e-12),
            ("W", 1.0),
            ("mA", 0.001),
            ("uA", 1e-6),
            ("ps", 1.0),
            ("ns", 1000.0),
        ] {
            assert_eq!(scale(text).factor(), factor, "{text}");
        }
        assert_eq!(pair_unit("1", "kohm", Resistance).factor(), 1000.0);
        assert_eq!(pair_unit("1k", "ohm", Resistance).factor(), 1000.0);
        assert_eq!(pair_unit("10k", "ohm", Resistance).factor(), 10000.0);
        assert_eq!(pair_unit("1meg", "ohm", Resistance).factor(), 1e6);
        assert_eq!(pair_unit("100k", "ohm", Resistance).factor(), 1e5);
    }

    /// Reads a unit string with the quantity its base name belongs to.
    fn scale(text: &str) -> Scale {
        [Time, Capacitance, Voltage, Current, Resistance, Power]
            .into_iter()
            .find_map(|quantity| parse(text, quantity))
            .unwrap_or_else(|| panic!("{text:?} is not a unit"))
    }

    #[test]
    fn a_power_of_ten_scale_is_the_same_however_it_is_written() {
        let nanosecond = unit("1ns", Time);
        for text in ["1000ps", "0.001us", "1e3ps", "1.0ns", "1000000fs", "1e-9s"] {
            assert_eq!(unit(text, Time), nanosecond, "{text}");
        }
        for (number, name) in [
            ("1", "ns"),
            ("1000", "ps"),
            ("1k", "ps"),
            ("1.0", "ns"),
            ("0.001", "us"),
        ] {
            assert_eq!(
                pair_unit(number, name, Time),
                nanosecond,
                "({number}, {name})"
            );
        }
        assert_eq!(nanosecond.factor(), 1000.0);
        assert_ne!(unit("10ns", Time), nanosecond);
        assert_ne!(pair_unit("2", "ns", Time), nanosecond);
    }

    #[test]
    fn scaling_a_number_moves_its_decimal_point() {
        let ns = unit("1ns", Time);
        for (text, value) in [
            ("0.0388", 38.8),
            ("0.0236", 23.6),
            ("0.0468", 46.8),
            ("0.0213", 21.3),
            ("0.0356861", 35.6861),
            ("0.0186", 18.6),
            ("0.0966", 96.6),
            ("0.6408", 640.8),
            ("21.3", 21300.0),
            ("-0.0388", -38.8),
            ("+1", 1000.0),
            ("1.", 1000.0),
            (".5", 500.0),
            ("007", 7000.0),
            ("1e-3", 1.0),
            ("1E3", 1e6),
            ("2.5e+00", 2500.0),
            ("0", 0.0),
            ("-0", -0.0),
            ("1e-5", 0.01),
            ("1000000", 1e9),
        ] {
            assert_eq!(ns.apply(text), Some(value), "{text:?}");
        }
        let ten_ps = unit("10ps", Time);
        for (text, value) in [("1.5", 15.0), ("2", 20.0), ("4.4", 44.0), ("0.11", 1.1)] {
            assert_eq!(ten_ps.apply(text), Some(value), "{text:?}");
        }
        let hundred_ff = pair_unit("100", "ff", Capacitance);
        for (text, value) in [
            ("0.025", 2.5),
            ("0.026", 2.6),
            ("0.024", 2.4),
            ("0.5", 50.0),
            ("0.03", 3.0),
        ] {
            assert_eq!(hundred_ff.apply(text), Some(value), "{text:?}");
        }
        let pf = pair_unit("1.0", "pf", Capacitance);
        for (text, value) in [
            ("0.00239619", 2.39619),
            ("0.00243644", 2.43644),
            ("0.00235595", 2.35595),
            ("0.0024", 2.4),
            ("0.35", 350.0),
            ("0.001", 1.0),
        ] {
            assert_eq!(pf.apply(text), Some(value), "{text:?}");
        }
    }

    #[test]
    fn decimal_time_intervals_round_only_after_cancellation() {
        assert_eq!(decimal_time_sum(&[(100.0, 1), (28.2, 1), (-128.2, 1)]), 0.0);
        assert_eq!(
            decimal_time_sum(&[(100.0, 1), (28.19, 1), (-128.2, 1)]),
            -0.01
        );
        // A large cycle count and shift can cancel even when their product
        // overflows a double. The remaining offset can be arbitrarily small.
        assert_eq!(
            decimal_time_sum(&[(1e300, 1_000_000_000), (-1e308, 10), (1e-300, 1)]),
            1e-300
        );
    }

    #[test]
    fn a_scaled_number_is_the_nearest_double_to_its_exact_value() {
        // Multiplying a rounded number by a rounded factor is not the same:
        // for `0.0388` by `10^3` it gives `38.800000000000004`.
        let scales = [
            (unit("1ns", Time), 3),
            (unit("10ps", Time), 1),
            (unit("100ps", Time), 2),
            (unit("1us", Time), 6),
            (unit("1ps", Time), 0),
            (unit("1fs", Time), -3),
            (pair_unit("100", "ff", Capacitance), 2),
            (pair_unit("1", "pf", Capacitance), 3),
            (pair_unit("1", "ff", Capacitance), 0),
            (pair_unit("1", "nf", Capacitance), 6),
            (pair_unit("1", "farad", Capacitance), 15),
        ];
        let mut texts = Vec::new();
        for whole in 0..10 {
            for fraction in (0..10000).step_by(7) {
                texts.push(format!("{whole}.{fraction:04}"));
            }
        }
        for text in [
            "0.00239619",
            "0.00243644",
            "0.0356861",
            "0.805197",
            "2507.4",
            "123456.789",
            "0.123456789012345",
            "99999999999999.9",
            // A measured transition printed with 17 significant digits.
            "23.159100000000002",
        ] {
            texts.push(text.to_owned());
        }
        for (scale, places) in scales {
            for text in &texts {
                assert_eq!(
                    scale.apply(text),
                    Some(moved(text, places)),
                    "{text:?} scaled by 10^{places}"
                );
            }
        }
    }

    #[test]
    fn a_number_that_is_not_a_finite_decimal_is_not_read() {
        let ns = unit("1ns", Time);
        for text in [
            "",
            "inf",
            "-inf",
            "Infinity",
            "NaN",
            "-nan",
            "1_000",
            "0x10",
            "1e",
            "1e+",
            "e3",
            "1.5.2",
            " 1",
            "1 ",
            "1,5",
            "1e400",
            "1e999",
            "1.7976931348623157e308",
            "1e-400",
            ".",
            "+",
            "-",
        ] {
            assert_eq!(ns.apply(text), None, "{text:?}");
        }
    }

    #[test]
    fn scaled_decimals_at_the_limits_of_f64_round_trip() {
        for value in [f64::MAX, f64::MIN_POSITIVE, f64::from_bits(1)] {
            for signed in [value, -value] {
                let text = format!("{signed:.16e}");
                assert_eq!(Scale::IDENTITY.apply(&text), Some(signed), "{text}");
            }
        }
        let fs = unit("1fs", Time);
        assert_eq!(fs.apply("1e-320"), Some(1e-323));
        assert_eq!(fs.apply("1e310"), Some(1e307));
    }

    #[test]
    fn a_number_with_more_digits_than_a_decimal_keeps_is_still_read() {
        let ns = unit("1ns", Time);
        for (text, close_to) in [
            ("0.12345678901234567890123", 123.45678901234568),
            ("123456789012345678901", 1.2345678901234568e23),
            ("0.000000000000000000001", 1e-18),
        ] {
            let got = ns
                .apply(text)
                .unwrap_or_else(|| panic!("{text:?} should be read"));
            assert!(
                (got - close_to).abs() <= close_to.abs() * 1e-12,
                "{text:?}: got {got}, near {close_to}"
            );
        }
    }

    #[test]
    fn units_ignore_case_and_read_micro_as_u() {
        assert_eq!(unit("1NS", Time), unit("1ns", Time));
        assert_eq!(unit("1nS", Time), unit("1ns", Time));
        assert_eq!(pair_unit("1", "PF", Capacitance), unit("1pf", Capacitance));
        assert_eq!(pair_unit("1", "pF", Capacitance), unit("1pF", Capacitance));
        assert_eq!(unit("1KOHM", Resistance), unit("1kohm", Resistance));
        assert_eq!(unit("1kOhm", Resistance), unit("1kohm", Resistance));
        assert_eq!(unit("1MEGohm", Resistance).factor(), 1e6);
        assert_eq!(pair_unit("1MEG", "ohm", Resistance).factor(), 1e6);
        assert_eq!(unit("1\u{b5}s", Time), unit("1us", Time));
        assert_eq!(unit("1\u{3bc}A", Current), unit("1uA", Current));
        assert_eq!(unit("1msec", Time), unit("1ms", Time));
        assert_eq!(unit("1usec", Time), unit("1us", Time));
        assert_eq!(unit("1nsec", Time), unit("1ns", Time));
        assert_eq!(unit("1FARAD", Capacitance).factor(), 1e15);
        assert_eq!(unit("1WATT", Power).factor(), 1.0);
        assert_eq!(unit("1VOLT", Voltage).factor(), 1.0);
        assert_eq!(unit("1AMP", Current).factor(), 1.0);
    }

    #[test]
    fn something_that_is_not_a_unit_is_not_one() {
        for (text, quantity) in [
            ("", Time),
            ("1", Time),
            ("1 parsec", Time),
            ("1ns ", Time),
            (" 1ns", Time),
            ("1secX", Time),
            ("1H", Voltage),
            ("1pf", Time),
            ("1ns", Capacitance),
            ("0ns", Time),
            ("-1ns", Time),
            ("1e999ns", Time),
            ("1meg", Resistance),
            ("1k", Resistance),
            ("1faraday", Capacitance),
            ("1ohms", Resistance),
            ("1m", Current),
            ("1min", Time),
            ("1.5.2ns", Time),
            ("1n", Time),
        ] {
            assert_eq!(parse(text, quantity), None, "{text:?} as {quantity:?}");
        }
    }

    #[test]
    fn a_unit_that_is_not_a_power_of_ten_keeps_its_mantissa() {
        assert_eq!(unit("2.5ns", Time).factor(), 2500.0);
        assert_eq!(unit("0.5ns", Time).factor(), 500.0);
        assert_eq!(unit("1.5ps", Time).factor(), 1.5);
        assert_eq!(pair_unit("2.5", "pF", Capacitance).factor(), 2500.0);
        let two_and_a_half_ns = unit("2.5ns", Time);
        assert_eq!(two_and_a_half_ns.apply("40"), Some(100000.0));
        assert_eq!(two_and_a_half_ns.apply("1"), Some(2500.0));
        let got = two_and_a_half_ns.apply("0.0388").expect("finite");
        assert!((got - 97.0).abs() < 1e-11, "got {got}");
        assert_eq!(unit("2.5ns", Time).apply("inf"), None);
    }

    #[test]
    fn a_pair_says_which_of_its_two_parts_is_at_fault() {
        for number in ["x", "-1", "0", "", "1 ns", "1.5.2", "inf"] {
            assert_eq!(
                pair(number, "pf", Capacitance),
                Err(UnitPart::Number),
                "{number:?}"
            );
        }
        for name in ["furlong", "ns", "", "pf pf", "1pf"] {
            assert_eq!(
                pair("1", name, Capacitance),
                Err(UnitPart::Unit),
                "{name:?}"
            );
        }
        assert_eq!(pair("1", "pf", Capacitance), Ok(unit("1pf", Capacitance)));
        assert_eq!(pair("1k", "ohm", Resistance), Ok(unit("1kohm", Resistance)));
        assert_eq!(pair("1", "pf", Time), Err(UnitPart::Unit));
    }

    #[test]
    fn powers_of_ten_are_exact_where_they_can_be() {
        for exponent in 0..=22 {
            let power = 10f64.powi(exponent);
            assert_eq!(
                times_power_of_ten(1.0, exponent),
                Some(power),
                "10^{exponent}"
            );
            assert_eq!(
                times_power_of_ten(1.0, -exponent),
                Some(1.0 / power),
                "10^-{exponent}"
            );
            assert_eq!(shift(1, exponent), Some(power));
            assert_eq!(shift(1, -exponent), Some(1.0 / power));
            assert_eq!(shift(388, -exponent), Some(388.0 / power));
            assert_eq!(shift(388, exponent), Some(388.0 * power));
        }
        assert_eq!(times_power_of_ten(1.0, 22), Some(1e22));
        let far = times_power_of_ten(1.0, 23).expect("finite");
        assert!((far - 1e23).abs() < 1e23 * 1e-14, "{far}");
        // Past the exact powers the result is as close as repeated
        // multiplication gets, which is within an ulp or so.
        let far = times_power_of_ten(1.0, 308).expect("finite");
        assert!((far - 1e308).abs() < 1e308 * 1e-14, "{far}");
        let far = times_power_of_ten(1.0, -308).expect("finite");
        assert!((far - 1e-308).abs() < 1e-308 * 1e-14, "{far}");
        assert_eq!(times_power_of_ten(1.0, 309), None);
        assert_eq!(times_power_of_ten(1.0, 400), None);
        assert_eq!(times_power_of_ten(1.0, -400), None);
        assert_eq!(times_power_of_ten(1.0, i32::MAX), None);
        assert_eq!(times_power_of_ten(1.0, i32::MIN), None);
        assert_eq!(times_power_of_ten(f64::INFINITY, 0), None);
        assert_eq!(shift(10u64.pow(19), 0), Some(1e19));
        assert!(shift(u64::MAX, 0).expect("finite") > 1.8e19);
        assert_eq!(shift(0, 0), Some(0.0));
        assert_eq!(shift(0, i32::MAX), Some(0.0));
        assert_eq!(shift(0, i32::MIN), Some(0.0));
        assert_eq!(shift(1, i32::MAX), None);
        assert_eq!(shift(1, i32::MIN), None);
        assert_eq!(shift(1, 309), None);
    }

    #[test]
    fn a_significand_is_a_power_of_ten_or_is_not() {
        assert_eq!(factors_of_ten(1), Some(0));
        assert_eq!(factors_of_ten(10), Some(1));
        assert_eq!(factors_of_ten(1_000_000), Some(6));
        assert_eq!(factors_of_ten(u64::MAX / 10), None);
        assert_eq!(factors_of_ten(2), None);
        assert_eq!(factors_of_ten(15), None);
        assert_eq!(factors_of_ten(1000000000000000001), None);
        assert_eq!(factors_of_ten(0), None);
        assert_eq!(factors_of_ten(10u64.pow(19)), Some(19));
    }

    #[test]
    fn every_quantity_has_its_scale() {
        let units = Units {
            time: unit("1ns", Time),
            capacitance: pair_unit("1", "pf", Capacitance),
            voltage: unit("1mV", Voltage),
            current: unit("1uA", Current),
            resistance: pair_unit("10", "ohm", Resistance),
            power: unit("1mW", Power),
        };
        assert_eq!(units.scale(Time), units.time);
        assert_eq!(units.scale(Capacitance), units.capacitance);
        assert_eq!(units.scale(Voltage), units.voltage);
        assert_eq!(units.scale(Current), units.current);
        assert_eq!(units.scale(Resistance), units.resistance);
        assert_eq!(units.scale(Power), units.power);
        assert_eq!(units.resistance.factor(), 10.0);
        assert_eq!(units.voltage.factor(), 0.001);
        assert_eq!(units.current.factor(), 1e-6);
        assert_eq!(units.power.factor(), 1e-3);
        assert_eq!(units.resistance.apply("5"), Some(50.0));
        assert_eq!(units.current.apply("2.5"), Some(2.5e-6));
    }

    #[test]
    fn internal_energy_scales_with_capacitance_and_voltage_squared() {
        let mut units = Units {
            time: unit("1ns", Time),
            capacitance: pair_unit("1", "pf", Capacitance),
            voltage: unit("1V", Voltage),
            current: unit("1mA", Current),
            resistance: unit("1kohm", Resistance),
            power: unit("1nW", Power),
        };
        // 1 pF × (1 V)² = 1 pJ.
        assert_eq!(units.energy().factor(), 1000.0);
        assert_eq!(units.energy().apply("0.00883352"), Some(8.83352));
        // 1 fF × (1 V)² = 1 fJ, the example in the User Guide.
        units.capacitance = pair_unit("1", "ff", Capacitance);
        assert_eq!(units.energy().factor(), 1.0);
        // 1 pF × (100 mV)² = 10 fJ.
        units.capacitance = pair_unit("1", "pf", Capacitance);
        units.voltage = unit("100mV", Voltage);
        assert_eq!(units.energy().factor(), 10.0);
        assert_eq!(units.energy().apply("0.11"), Some(1.1));
        // Neither the time unit nor the leakage power unit enters it.
        units.time = unit("10ps", Time);
        units.power = unit("1mW", Power);
        assert_eq!(units.energy().factor(), 10.0);

        // A scale that is a power of ten moves the decimal point, once.
        units.voltage = unit("1V", Voltage);
        for text in ["0.00883352", "0.0482833", "12.3456789", "0.001", "250.0"] {
            assert_eq!(
                units.energy().apply(text),
                Some(moved(text, 3)),
                "{text:?} in pJ"
            );
        }
        // A unit that is not a power of ten keeps its mantissa: (2.5, pf) at
        // 1 V is 2500 fJ.
        units.capacitance = pair_unit("2.5", "pf", Capacitance);
        assert_eq!(units.energy().factor(), 2500.0);
        assert_eq!(units.energy().apply("1"), Some(2500.0));

        // Past what a double holds the scale reads no number, as for any unit.
        units.capacitance = pair_unit("1", "pf", Capacitance);
        units.voltage = unit("1e160V", Voltage);
        assert!(units.voltage.factor().is_finite());
        assert_eq!(units.energy().factor(), f64::INFINITY);
        assert_eq!(units.energy().apply("1"), None);
    }
}
