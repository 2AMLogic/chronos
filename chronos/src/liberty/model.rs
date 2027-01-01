//! The typed model of a Liberty library: its units, its slew thresholds, its
//! timing and power templates, cells, pins, timing arcs with their NLDM
//! tables, and power data.
//!
//! [`Library::from_ast`] walks the tree that [`parse`](super::parse) made and
//! reads what a timing or a power engine needs from it, by the published
//! attribute definitions (Liberty User Guide: the `library`,
//! `lu_table_template`, `power_lut_template`, `cell`, `pin`, `timing`,
//! `leakage_power` and `internal_power` groups). Everything the model keeps
//! is in canonical units, picoseconds, femtofarads, watts and femtojoules,
//! and each number was scaled once, as it was read. A pin's `function` and
//! the expression attributes of a cell's `ff` and `latch` groups are read as
//! [`Expr`] boolean expressions, and every name in them must be a pin of the
//! cell, a member of one of its `bus` or `bundle` groups, or a state variable
//! of one of those groups, wherever in the cell it is declared. The `bus`,
//! `bundle` and `type` groups are read for those names only: their timing,
//! power and capacitance are passed over, like a `statetable` group, which
//! is not read at all. A `pg_pin` group is read for its name, `pg_type` and
//! `voltage_name`.
//!
//! Nothing here panics on input. A file that lacks something the model needs,
//! or that says something the model cannot read, gives a [`LibertyError`]
//! with the span of the statement at fault.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::{Range, RangeInclusive};

use super::ast::{Attr, ComplexAttr, File, Group, Item, Pos, Span, Value, ValueKind};
use super::expr::{bus_members, member_range, Expr};
use super::units::{self, Quantity, Scale, UnitPart, Units};
use super::ParseError;
use crate::nldm::{NldmError, Table1d, Table2d};

/// A Liberty library: what [`Library::from_ast`] read from one `library`
/// group.
#[derive(Debug, Clone, PartialEq)]
pub struct Library {
    /// The name in `library ( name )`.
    pub name: String,
    /// The library's units, as scale factors to the canonical ones.
    pub units: Units,
    /// The `lu_table_template` groups, in file order.
    pub templates: Vec<TableTemplate>,
    /// The `power_lut_template` groups, in file order.
    pub power_templates: Vec<TableTemplate>,
    /// The thresholds between which the library measures a transition, and
    /// its slew derate: as stated, else at the defaults of the format.
    pub slew_thresholds: SlewThresholds,
    /// The thresholds between which the library measures a delay: as stated,
    /// else at the defaults of the format.
    pub delay_thresholds: DelayThresholds,
    /// The `default_max_capacitance` attribute, in femtofarads: the limit an
    /// output pin takes when it states no [`max_capacitance`](Pin::max_capacitance)
    /// of its own ([`Library::max_capacitance`](Self::max_capacitance)).
    pub default_max_capacitance: Option<f64>,
    /// The `default_max_transition` attribute, in picoseconds: the limit an
    /// output pin takes when it states no [`max_transition`](Pin::max_transition)
    /// of its own ([`Library::max_transition`](Self::max_transition)).
    pub default_max_transition: Option<f64>,
    /// The `default_max_fanout` attribute, a dimensionless number of fanout
    /// loads: the limit an output pin takes when it states no
    /// [`max_fanout`](Pin::max_fanout) of its own
    /// ([`Library::max_fanout`](Self::max_fanout)).
    pub default_max_fanout: Option<f64>,
    /// Fanout load of an input pin without an explicit `fanout_load`.
    pub default_fanout_load: Option<f64>,
    /// The `cell` groups, in file order.
    pub cells: Vec<Cell>,
}

impl Library {
    /// Reads the library of a parsed file.
    ///
    /// The file must hold exactly one `library` group; statements beside it,
    /// such as `define ( ... ) ;`, are not looked at. The group must give all
    /// six unit attributes and a template for every table that names one:
    /// a timing table names a `lu_table_template`, and a power table a
    /// `power_lut_template` of its name or a `lu_table_template` of it.
    /// `scalar`, the format's predefined template of one value, needs none,
    /// for a table of either kind. Power tables support at most two axes,
    /// including template overrides.
    ///
    /// The five slew attributes are read as written, each at its default
    /// where the group does not state it ([`SlewThresholds`]). A threshold
    /// that is not strictly between 0 and 100 %, a rising or a falling pair
    /// whose thresholds are equal, and a derate that is not a positive number
    /// are a [`LibertyError::InvalidSlew`].
    ///
    /// The three `default_max_*` attributes are read as written, scaled to
    /// femtofarads and picoseconds, and left out where the group does not
    /// state them ([`Library::default_max_capacitance`]); the model fills in
    /// no default of its own.
    ///
    /// A pin's `function` and the expressions of a cell's `ff` and `latch`
    /// groups are read as [`Expr`] boolean expressions. Every name in them
    /// must be a pin of the cell, a member of one of its `bus` or `bundle`
    /// groups, or a state variable of one of those groups, wherever in the
    /// cell it is declared. A bus declares its members in the `pin` groups
    /// inside it, and by its `bus_type` (Liberty Reference Manual R-2020.09,
    /// ch. 2, "bus Group"); a bundle in its `members` attribute and in the
    /// `pin` groups inside it (ch. 2, "bundle Group"). A range of members,
    /// `A[0:3]`, is declared when every member in it is.
    ///
    /// # Errors
    ///
    /// Returns a [`LibertyError`] naming the statement at fault when the file
    /// has no single library group, when a unit is missing or unknown, when a
    /// template, cell, pin, timing arc, sequential or power group lacks
    /// something the model reads or says something it cannot read, when an
    /// expression is malformed or names no pin, bus or bundle member, or
    /// state variable of its cell, or when a table's values do not fit its
    /// axes or the NLDM evaluator rejects the table.
    ///
    /// # Examples
    ///
    /// ```
    /// use chronos::liberty::{parse, Direction, Expr, Library, Table, TimingSense};
    ///
    /// let src = r#"
    ///   library (demo) {
    ///     time_unit : "1ns";
    ///     capacitive_load_unit (1, pf);
    ///     voltage_unit : "1V";
    ///     current_unit : "1mA";
    ///     pulling_resistance_unit (1, kohm);
    ///     leakage_power_unit : "nW";
    ///     lu_table_template (t) {
    ///       variable_1 : input_net_transition;
    ///       variable_2 : total_output_net_capacitance;
    ///       index_1 ("0.010, 0.100");
    ///       index_2 ("0.010, 0.200");
    ///     }
    ///     cell (inv) {
    ///       pin (A) { direction : input; capacitance : 0.002; }
    ///       pin (Y) {
    ///         direction : output;
    ///         function : "A'";
    ///         timing () {
    ///           related_pin : "A";
    ///           timing_sense : negative_unate;
    ///           cell_rise (t) {
    ///             values ("0.0213, 0.0388", "0.0255, 0.0431");
    ///           }
    ///         }
    ///       }
    ///     }
    ///   }
    /// "#;
    ///
    /// let library = Library::from_ast(&parse(src)?)?;
    /// assert_eq!(library.name, "demo");
    /// assert_eq!(library.units.time.factor(), 1000.0);
    ///
    /// let inv = library.cell("inv").expect("the library has the cell");
    /// let a = inv.pin("A").expect("the cell has the pin");
    /// // Scaled once, on the way in: 0.002 pF is 2 fF.
    /// assert_eq!((a.direction, a.capacitance), (Direction::Input, Some(2.0)));
    /// // An input pin has no function, and the output's names the input.
    /// assert_eq!(a.function, None);
    ///
    /// let y = inv.pin("Y").expect("the cell has the pin");
    /// let function = y.function.as_ref().expect("the output has a function");
    /// assert_eq!(function, &Expr::parse("A'")?);
    /// assert!(function.eval(&|name| (name == "A").then_some(false)));
    ///
    /// let arc = &y.timing[0];
    /// assert_eq!(arc.timing_sense, Some(TimingSense::NegativeUnate));
    /// let Table::Two { table, .. } = arc.cell_rise.as_ref().expect("a cell_rise") else {
    ///     panic!("the template has two axes")
    /// };
    /// // 50 ps of input slew against 100 fF of load, between the table's points.
    /// assert!((table.eval(50.0, 100.0) - 31.477_192_982_456_14).abs() < 1e-9);
    /// # Ok::<(), chronos::liberty::LibertyError>(())
    /// ```
    pub fn from_ast(file: &File<'_>) -> Result<Self, LibertyError> {
        let mut found = None;
        for item in &file.items {
            if let Item::Group(group) = item {
                if group.name == "library" {
                    if found.is_some() {
                        return Err(LibertyError::DuplicateLibrary {
                            span: group.name_span,
                        });
                    }
                    found = Some(group);
                }
            }
        }
        let group = found.ok_or(LibertyError::NoLibrary { span: file.span })?;
        let name = group_name(group, "library")?.to_owned();
        let units = Units::of(group)?;
        let templates = ParsedTemplate::collect(&group.items, units, TIMING_TEMPLATE)?;
        let power_templates = ParsedTemplate::collect(&group.items, units, POWER_TEMPLATE)?;
        let buses = Buses::of(group);
        let cells = Cell::collect(
            &group.items,
            units,
            Templates {
                timing: &templates,
                power: &power_templates,
            },
            &buses,
        )?;
        Ok(Self {
            name,
            units,
            templates: templates.into_iter().map(|t| t.model).collect(),
            power_templates: power_templates.into_iter().map(|t| t.model).collect(),
            slew_thresholds: SlewThresholds::of(group)?,
            delay_thresholds: DelayThresholds::of(group),
            default_max_capacitance: optional(
                &group.items,
                "default_max_capacitance",
                units.capacitance,
            )?,
            default_max_transition: optional(&group.items, "default_max_transition", units.time)?,
            default_fanout_load: optional(&group.items, "default_fanout_load", Scale::IDENTITY)?,
            default_max_fanout: optional(&group.items, "default_max_fanout", Scale::IDENTITY)?,
            cells,
        })
    }

    /// The limit of `pin` on the capacitance it drives, in femtofarads: the
    /// `max_capacitance` of the pin, else the `default_max_capacitance` of
    /// the library for an output pin (Liberty Reference Manual R-2020.09,
    /// table 1). `None` when neither states one, which is not a
    /// limit of zero.
    ///
    /// OpenSTA 3.1.0 does not check `default_max_capacitance`; applying it
    /// is a deliberate divergence.
    pub fn max_capacitance(&self, pin: &Pin) -> Option<f64> {
        pin.max_capacitance
            .or(pin.output_default(self.default_max_capacitance))
    }

    /// The limit of the transition at `pin`, in picoseconds: the
    /// `max_transition` of the pin, else the `default_max_transition` of the
    /// library for an output pin (Liberty Reference Manual R-2020.09, table 1).
    pub fn max_transition(&self, pin: &Pin) -> Option<f64> {
        pin.max_transition
            .or(pin.output_default(self.default_max_transition))
    }

    /// The limit of the fanout `pin` drives, as a sum of fanout loads: the
    /// `max_fanout` of the pin, else the `default_max_fanout` of the
    /// library for an output pin. `None` when neither applies.
    pub fn max_fanout(&self, pin: &Pin) -> Option<f64> {
        pin.max_fanout
            .or(pin.output_default(self.default_max_fanout))
    }

    /// The `lu_table_template` called `name`.
    pub fn template(&self, name: &str) -> Option<&TableTemplate> {
        self.templates.iter().find(|template| template.name == name)
    }

    /// The `power_lut_template` called `name`.
    pub fn power_template(&self, name: &str) -> Option<&TableTemplate> {
        self.power_templates
            .iter()
            .find(|template| template.name == name)
    }

    /// The cell called `name`.
    pub fn cell(&self, name: &str) -> Option<&Cell> {
        self.cells.iter().find(|cell| cell.name == name)
    }
}

impl Units {
    /// The six unit attributes of a `library` group.
    fn of(library: &Group<'_>) -> Result<Self, LibertyError> {
        let at = library.name_span;
        let items = &library.items[..];
        Ok(Self {
            time: unit(items, "time_unit", Quantity::Time, at)?,
            capacitance: unit(items, "capacitive_load_unit", Quantity::Capacitance, at)?,
            voltage: unit(items, "voltage_unit", Quantity::Voltage, at)?,
            current: unit(items, "current_unit", Quantity::Current, at)?,
            resistance: unit(items, "pulling_resistance_unit", Quantity::Resistance, at)?,
            power: unit(items, "leakage_power_unit", Quantity::Power, at)?,
        })
    }
}

/// The thresholds between which a library measures a transition, and the
/// factor that normalizes its slews to the 10–90 % thresholds.
///
/// A `library` group states them with five simple attributes (Liberty
/// Reference Manual R-2020.09, ch. 2, "library Group"; Liberty User Guide
/// R-2020.09, the `slew_derate_from_library` attribute of the `library` group):
///
/// | Attribute | Default | Field |
/// |---|---|---|
/// | `slew_lower_threshold_pct_rise` | 10.0 | [`lower_rise`](Self::lower_rise) |
/// | `slew_upper_threshold_pct_rise` | 90.0 | [`upper_rise`](Self::upper_rise) |
/// | `slew_lower_threshold_pct_fall` | 90.0 | [`lower_fall`](Self::lower_fall) |
/// | `slew_upper_threshold_pct_fall` | 10.0 | [`upper_fall`](Self::upper_fall) |
/// | `slew_derate_from_library` | 1.0 | [`derate`](Self::derate) |
///
/// The thresholds are percentages of the voltage swing. Every transition time
/// of the library is the time an edge takes between them: along the
/// `input_net_transition` axis of a template and in the `rise_transition`
/// and `fall_transition` tables. The defaults name the lower threshold as
/// the one the edge starts from, which for a falling edge is the larger
/// percentage. Libraries also name the lower voltage on both edges, so the
/// two thresholds are kept as written, and which ends the transition is left
/// to whoever uses them.
///
/// The derate is the factor the library normalized its slews with: the
/// multiplicative factor used to normalize the slews in the library (Liberty
/// User Guide R-2020.09, `slew_derate_from_library`). A transition in a
/// table is the one measured between the thresholds divided by it, so a
/// table value times the derate is that transition; the guide gives the
/// factor as that transition over the 10–90 % transition of the same edge.
/// It is 1.0 where nothing is stated, and, by the guide, between 0.4 and 1.0
/// and required as soon as the thresholds are not 10 and 90 %. The model
/// reads any positive number, and [`number`] has refused what is not finite.
/// Only an exact 1.0 counts as no
/// normalization: any other value, however close, says the slews are
/// normalized.
///
/// The delay thresholds, `input_threshold_pct_rise` and the other three, are
/// not read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlewThresholds {
    /// `slew_lower_threshold_pct_rise`, in percent.
    pub lower_rise: f64,
    /// `slew_upper_threshold_pct_rise`, in percent.
    pub upper_rise: f64,
    /// `slew_lower_threshold_pct_fall`, in percent.
    pub lower_fall: f64,
    /// `slew_upper_threshold_pct_fall`, in percent.
    pub upper_fall: f64,
    /// `slew_derate_from_library`: the library's transition at its
    /// thresholds, as a multiple of its 10–90 % transition.
    pub derate: f64,
}

impl Default for SlewThresholds {
    /// The thresholds and the derate of a library that states none of them.
    fn default() -> Self {
        Self {
            lower_rise: 10.0,
            upper_rise: 90.0,
            lower_fall: 90.0,
            upper_fall: 10.0,
            derate: 1.0,
        }
    }
}

impl SlewThresholds {
    /// The five slew attributes of a `library` group, each at its default
    /// where the group does not state it.
    fn of(library: &Group<'_>) -> Result<Self, LibertyError> {
        let items = &library.items[..];
        let rise = pair(
            items,
            ("slew_lower_threshold_pct_rise", 10.0),
            ("slew_upper_threshold_pct_rise", 90.0),
        )?;
        let fall = pair(
            items,
            ("slew_lower_threshold_pct_fall", 90.0),
            ("slew_upper_threshold_pct_fall", 10.0),
        )?;
        let (derate, at) = stated(items, "slew_derate_from_library", 1.0)?;
        if let Some(attr) = at.filter(|_| derate <= 0.0) {
            return Err(invalid_slew("slew_derate_from_library", attr));
        }
        Ok(Self {
            lower_rise: rise.0,
            upper_rise: rise.1,
            lower_fall: fall.0,
            upper_fall: fall.1,
            derate,
        })
    }
}

/// The thresholds between which a library measures a delay: the four
/// `*_threshold_pct_*` attributes of a `library` group, each at its default
/// of 50 % where the group does not state it (Liberty Reference Manual
/// R-2020.09, ch. 2, "library Group").
///
/// | Attribute | Default | Field |
/// |---|---|---|
/// | `input_threshold_pct_rise` | 50.0 | [`input_rise`](Self::input_rise) |
/// | `input_threshold_pct_fall` | 50.0 | [`input_fall`](Self::input_fall) |
/// | `output_threshold_pct_rise` | 50.0 | [`output_rise`](Self::output_rise) |
/// | `output_threshold_pct_fall` | 50.0 | [`output_fall`](Self::output_fall) |
///
/// The analysis reads its delays as if every threshold were 50 %, whatever
/// the library states. The model keeps them so that a library derived from
/// this one can state them in turn, as a black-box model of a block does
/// ([`crate::timing_model`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DelayThresholds {
    /// `input_threshold_pct_rise`, in percent.
    pub input_rise: f64,
    /// `input_threshold_pct_fall`, in percent.
    pub input_fall: f64,
    /// `output_threshold_pct_rise`, in percent.
    pub output_rise: f64,
    /// `output_threshold_pct_fall`, in percent.
    pub output_fall: f64,
}

impl Default for DelayThresholds {
    /// The thresholds of a library that states none of them.
    fn default() -> Self {
        Self {
            input_rise: 50.0,
            input_fall: 50.0,
            output_rise: 50.0,
            output_fall: 50.0,
        }
    }
}

impl DelayThresholds {
    /// The four delay attributes of a `library` group, each at its default
    /// where the group does not state a number. An attribute the model cannot
    /// read is left at its default too: the analysis takes no delay from it,
    /// so a library that states it oddly still loads, as it did before the
    /// model kept these thresholds.
    fn of(library: &Group<'_>) -> Self {
        let items = &library.items[..];
        let threshold = |name| stated(items, name, 50.0).map_or(50.0, |(value, _)| value);
        Self {
            input_rise: threshold("input_threshold_pct_rise"),
            input_fall: threshold("input_threshold_pct_fall"),
            output_rise: threshold("output_threshold_pct_rise"),
            output_fall: threshold("output_threshold_pct_fall"),
        }
    }
}

/// The lower and the upper threshold of one edge, each a percentage strictly
/// between 0 and 100, and the two distinct: as the group states them, else
/// at their defaults.
fn pair(
    items: &[Item<'_>],
    (lower_name, lower_default): (&'static str, f64),
    (upper_name, upper_default): (&'static str, f64),
) -> Result<(f64, f64), LibertyError> {
    let (lower, lower_at) = stated(items, lower_name, lower_default)?;
    let (upper, upper_at) = stated(items, upper_name, upper_default)?;
    let is_percent = |value| value > 0.0 && value < 100.0;
    // A default is in range, so a value outside it was stated.
    if let Some(attr) = lower_at.filter(|_| !is_percent(lower)) {
        return Err(invalid_slew(lower_name, attr));
    }
    if let Some(attr) = upper_at.filter(|_| !is_percent(upper)) {
        return Err(invalid_slew(upper_name, attr));
    }
    // The defaults differ, so of two equal thresholds one was stated.
    if let Some(attr) = upper_at.or(lower_at).filter(|_| lower == upper) {
        let name = if upper_at.is_some() {
            upper_name
        } else {
            lower_name
        };
        return Err(invalid_slew(name, attr));
    }
    Ok((lower, upper))
}

/// The error for the slew attribute `name` stated by `attr`.
fn invalid_slew(name: &'static str, attr: &Attr<'_>) -> LibertyError {
    LibertyError::InvalidSlew {
        attribute: name,
        text: attr.value.unquoted().to_owned(),
        span: attr.value.span,
    }
}

/// The simple attribute called `name` as a number without a unit, at
/// `default` when the group does not state it, with the attribute where it
/// is stated.
fn stated<'a>(
    items: &'a [Item<'a>],
    name: &'static str,
    default: f64,
) -> Result<(f64, Option<&'a Attr<'a>>), LibertyError> {
    match simple(items, name)? {
        Some(attr) => Ok((number(Scale::IDENTITY, &attr.value)?, Some(attr))),
        None => Ok((default, None)),
    }
}

/// The scale of one unit attribute, in either spelling: `"1ns"` or `( 1.0, ns )`.
fn unit(
    items: &[Item<'_>],
    name: &'static str,
    quantity: Quantity,
    at: Span,
) -> Result<Scale, LibertyError> {
    match attribute(items, name)? {
        None => Err(LibertyError::MissingUnit {
            unit: name,
            span: at,
        }),
        Some(Attribute::Simple(attr)) => {
            units::parse(attr.value.unquoted(), quantity).ok_or_else(|| LibertyError::UnknownUnit {
                text: attr.value.unquoted().to_owned(),
                span: attr.value.span,
            })
        }
        Some(Attribute::Complex(attr)) => {
            match attr.values.as_slice() {
                [number, unit] => units::pair(number.unquoted(), unit.unquoted(), quantity)
                    .map_err(|part| match part {
                        UnitPart::Number => LibertyError::InvalidNumber {
                            text: number.unquoted().to_owned(),
                            span: number.span,
                        },
                        UnitPart::Unit => LibertyError::UnknownUnit {
                            text: unit.unquoted().to_owned(),
                            span: unit.span,
                        },
                    }),
                _ => Err(LibertyError::AttributeForm {
                    attribute: name,
                    span: attr.span,
                }),
            }
        }
    }
}

/// The name of the group that templates timing tables.
const TIMING_TEMPLATE: &str = "lu_table_template";

/// The name of the group that templates power tables.
const POWER_TEMPLATE: &str = "power_lut_template";

/// The name of the template that the format defines beforehand, for either
/// kind of table: one value and no axis, for a pin whose energy, delay,
/// transition or constraint depends on nothing (Liberty User Guide, ch. 8,
/// "Scalar power_lut_template Group"). A table of either kind that names it
/// needs no template group.
const SCALAR: &str = "scalar";

/// A `lu_table_template` or `power_lut_template` group: the axes that the
/// tables of its name share.
#[derive(Debug, Clone, PartialEq)]
pub struct TableTemplate {
    /// The name in `lu_table_template ( name )` or
    /// `power_lut_template ( name )`.
    pub name: String,
    /// What the first axis holds.
    pub variable_1: Variable,
    /// What the second axis holds, or `None` for a one-dimensional template.
    pub variable_2: Option<Variable>,
    /// The points of the first axis, in canonical units, as written.
    pub index_1: Vec<f64>,
    /// The points of the second axis, in canonical units, as written.
    pub index_2: Option<Vec<f64>>,
}

/// Keep the third-axis declaration until all power table references are resolved,
/// including references to timing templates.
struct ParsedTemplate {
    model: TableTemplate,
    third_axis: Option<Span>,
}

/// The templates of a library, by the group each was read from.
#[derive(Clone, Copy)]
struct Templates<'a> {
    /// The `lu_table_template` groups.
    timing: &'a [ParsedTemplate],
    /// The `power_lut_template` groups.
    power: &'a [ParsedTemplate],
}

impl<'a> Templates<'a> {
    /// The template called `name` that a table of `kind` refers to, and the
    /// group it was read from.
    ///
    /// A timing table names a `lu_table_template`. A power table names a
    /// `power_lut_template`; when the library has none of that name, a
    /// `lu_table_template` of it serves, the two groups having one form.
    fn find(self, kind: TableKind, name: &str) -> Option<(&'a ParsedTemplate, &'static str)> {
        let named = |templates: &'a [ParsedTemplate]| {
            templates
                .iter()
                .find(|template| template.model.name == name)
        };
        if kind.is_power() {
            named(self.power)
                .map(|template| (template, POWER_TEMPLATE))
                .or_else(|| named(self.timing).map(|template| (template, TIMING_TEMPLATE)))
        } else {
            named(self.timing).map(|template| (template, TIMING_TEMPLATE))
        }
    }
}

impl ParsedTemplate {
    /// The templates among the items of the `library` group that are groups
    /// of kind `kind`, in file order.
    fn collect(
        items: &[Item<'_>],
        units: Units,
        kind: &'static str,
    ) -> Result<Vec<Self>, LibertyError> {
        let mut templates: Vec<Self> = Vec::new();
        for item in items {
            if let Item::Group(group) = item {
                if group.name == kind {
                    let model = TableTemplate::from_group(group, units, kind)?;
                    if templates.iter().any(|other| other.model.name == model.name) {
                        return Err(LibertyError::DuplicateName {
                            group: kind,
                            name: model.name,
                            span: group.name_span,
                        });
                    }
                    templates.push(Self {
                        model,
                        third_axis: third_axis(&group.items),
                    });
                }
            }
        }
        Ok(templates)
    }
}

/// The first declaration of a third axis, on a template or a table.
fn third_axis(items: &[Item<'_>]) -> Option<Span> {
    items.iter().find_map(|item| {
        let name = match item {
            Item::Attr(attr) => attr.name,
            Item::ComplexAttr(attr) => attr.name,
            Item::Group(_) => return None,
        };
        matches!(name, "variable_3" | "index_3").then(|| item.span())
    })
}

impl TableTemplate {
    /// Reads a template group of kind `kind`, one of the two template groups.
    ///
    /// The group must give `variable_1` and `index_1`, and `variable_2` and
    /// `index_2` together or neither. The model retains the first two axes.
    /// A power table referencing a third axis reports its declaration.
    fn from_group(
        group: &Group<'_>,
        units: Units,
        kind: &'static str,
    ) -> Result<Self, LibertyError> {
        let at = group.name_span;
        let missing = |attribute: &'static str| LibertyError::MissingAttribute {
            group: kind,
            attribute,
            span: at,
        };
        let name = group_name(group, kind)?.to_owned();
        let variable_1 = match simple(&group.items, "variable_1")? {
            Some(attr) => variable(&attr.value)?,
            None => return Err(missing("variable_1")),
        };
        let variable_2 = match simple(&group.items, "variable_2")? {
            Some(attr) => Some(variable(&attr.value)?),
            None => None,
        };
        let index_1 = match complex(&group.items, "index_1")? {
            Some(attr) => numbers(units.scale(variable_1.quantity()), attr)?,
            None => return Err(missing("index_1")),
        };
        let index_2 = match (complex(&group.items, "index_2")?, variable_2) {
            (Some(attr), Some(variable)) => Some(numbers(units.scale(variable.quantity()), attr)?),
            (None, None) => None,
            (Some(_), None) => return Err(missing("variable_2")),
            (None, Some(_)) => return Err(missing("index_2")),
        };
        Ok(Self {
            name,
            variable_1,
            variable_2,
            index_1,
            index_2,
        })
    }
}

/// A `cell` group.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// The name in `cell ( name )`.
    pub name: String,
    /// The `cell_leakage_power` attribute, in watts.
    ///
    /// The format takes a missing or negative value to mean the library's
    /// `default_cell_leakage_power`. The model reads no default: it keeps
    /// what the cell says, or nothing.
    pub cell_leakage_power: Option<f64>,
    /// The `ff` group of the cell: its flip-flop, when it has one.
    pub ff: Option<FlipFlop>,
    /// The `latch` groups of the cell, in file order.
    pub latches: Vec<Latch>,
    /// The `leakage_power` groups of the cell, in file order.
    pub leakage_power: Vec<LeakagePower>,
    /// Whether the library excludes this cell from use during optimization.
    pub dont_use: bool,
    /// The `clock_gating_integrated_cell` attribute, as written: the kind of
    /// integrated clock gate the cell is, such as `latch_posedge`.
    pub clock_gating_integrated_cell: Option<String>,
    /// The `cell_footprint` attribute, as written.
    pub cell_footprint: Option<String>,
    /// The `pin` groups of the cell, in file order.
    pub pins: Vec<Pin>,
    /// The `pg_pin` groups of the cell, in file order: its supply pins.
    pub pg_pins: Vec<PgPin>,
    /// Whether the cell has a `three_state` pin attribute, a `bus`, or a
    /// `bundle` whose behavior the scalar pin model does not capture.
    pub has_unmodeled_pins: bool,
}

impl Cell {
    /// The cells among `items`, in file order.
    fn collect(
        items: &[Item<'_>],
        units: Units,
        templates: Templates<'_>,
        buses: &Buses,
    ) -> Result<Vec<Self>, LibertyError> {
        let mut cells: Vec<Self> = Vec::new();
        for item in items {
            if let Item::Group(group) = item {
                if group.name == "cell" {
                    let cell = Self::from_group(group, units, templates, buses)?;
                    if cells.iter().any(|other| other.name == cell.name) {
                        return Err(LibertyError::DuplicateName {
                            group: "cell",
                            name: cell.name,
                            span: group.name_span,
                        });
                    }
                    cells.push(cell);
                }
            }
        }
        Ok(cells)
    }

    /// Reads a `cell` group.
    ///
    /// The expressions of the cell's pins and of its `ff` and `latch` groups
    /// may name any pin of the cell, any member of its `bus` and `bundle`
    /// groups, and any state variable of those groups, wherever in the cell
    /// it is declared.
    fn from_group(
        group: &Group<'_>,
        units: Units,
        templates: Templates<'_>,
        buses: &Buses,
    ) -> Result<Self, LibertyError> {
        let names = Names::of(group, buses);
        let mut pins: Vec<Pin> = Vec::new();
        let mut pg_pins: Vec<PgPin> = Vec::new();
        let mut has_unmodeled_pins = false;
        let mut leakage_power: Vec<LeakagePower> = Vec::new();
        let mut latches: Vec<Latch> = Vec::new();
        let mut ff: Option<FlipFlop> = None;
        for item in &group.items {
            let Item::Group(inner) = item else {
                continue;
            };
            match inner.name {
                "pin" => {
                    let name_span = inner.name_span;
                    let pin = Pin::from_group(inner, units, templates, &names)?;
                    has_unmodeled_pins |= pin.tristate;
                    if pins.iter().any(|other| other.name == pin.name) {
                        return Err(LibertyError::DuplicateName {
                            group: "pin",
                            name: pin.name,
                            span: name_span,
                        });
                    }
                    pins.push(pin);
                }
                "pg_pin" => pg_pins.push(PgPin {
                    name: group_name(inner, "pg_pin")?.to_owned(),
                    pg_type: text(&inner.items, "pg_type")?,
                    voltage_name: text(&inner.items, "voltage_name")?,
                }),
                "bus" | "bundle" => has_unmodeled_pins = true,
                "leakage_power" => leakage_power.push(LeakagePower::from_group(inner, units)?),
                "ff" => {
                    if ff.is_some() {
                        return Err(LibertyError::DuplicateGroup {
                            group: "ff",
                            span: inner.name_span,
                        });
                    }
                    ff = Some(FlipFlop::from_group(inner, &names)?);
                }
                "latch" => latches.push(Latch::from_group(inner, &names)?),
                _ => {}
            }
        }
        Ok(Self {
            name: group_name(group, "cell")?.to_owned(),
            cell_leakage_power: optional(&group.items, "cell_leakage_power", units.power)?,
            ff,
            latches,
            leakage_power,
            dont_use: keyword(&group.items, "dont_use", |value| value.parse().ok())?
                .unwrap_or(false),
            cell_footprint: text(&group.items, "cell_footprint")?,
            clock_gating_integrated_cell: text(&group.items, "clock_gating_integrated_cell")?,
            pins,
            pg_pins,
            has_unmodeled_pins,
        })
    }

    /// The pin called `name`.
    pub fn pin(&self, name: &str) -> Option<&Pin> {
        self.pins.iter().find(|pin| pin.name == name)
    }
}

/// The names the expressions of one cell may use, taken as written before
/// anything is checked, so that an expression may name a pin, a bus or a
/// bundle member, or a state variable declared after it.
struct Names<'a> {
    /// Each name as written: the argument of a `pin`, `ff`, `latch`, `bus`
    /// or `bundle` group of the cell, of a `pin` group inside a bus or a
    /// bundle, and of a bundle's `members` attribute.
    written: Vec<&'a str>,
    /// Intervals with the same spelling, sorted by their first index.
    members: BTreeMap<MemberSpelling, Vec<RangeInclusive<i128>>>,
}

impl<'a> Names<'a> {
    fn of(cell: &Group<'a>, buses: &Buses) -> Self {
        let local = BusType::collect(&cell.items);
        let mut names = Self {
            written: Vec::new(),
            members: BTreeMap::new(),
        };
        for item in &cell.items {
            let Item::Group(group) = item else {
                continue;
            };
            match group.name {
                "pin" | "ff" | "latch" | "bus" | "bundle" => {
                    names.written.extend(group.args.iter().map(Value::unquoted));
                }
                _ => continue,
            }
            if !matches!(group.name, "bus" | "bundle") {
                continue;
            }
            let spelling = buses
                .style
                .as_ref()
                .zip(group.args.first())
                .map(|(style, arg)| style.for_bus(arg.unquoted()));
            for item in &group.items {
                let values = match item {
                    Item::Group(pin) if pin.name == "pin" => &pin.args,
                    Item::ComplexAttr(attr) if group.name == "bundle" && attr.name == "members" => {
                        &attr.values
                    }
                    _ => continue,
                };
                for arg in values {
                    names.declare_member(arg.unquoted(), spelling.as_ref(), buses.style.as_ref());
                }
            }
            if group.name == "bus" {
                // A cell-local type shadows the library type even when its
                // attributes cannot be read.
                let kind = written(&group.items, "bus_type")
                    .ok()
                    .flatten()
                    .and_then(|name| {
                        local
                            .iter()
                            .chain(&buses.types)
                            .find(|kind| kind.name == name)
                    });
                if let (Some(spelling), Some(range)) =
                    (spelling, kind.and_then(|kind| kind.numbers.clone()))
                {
                    names.members.entry(spelling).or_default().push(range);
                }
            }
        }
        for ranges in names.members.values_mut() {
            ranges.sort_unstable_by_key(|range| *range.start());
        }
        names
    }

    /// Only member declarations can expand to other names. Keep the literal
    /// spelling as well, including when the type or the style is unreadable.
    fn declare_member(
        &mut self,
        name: &'a str,
        owner: Option<&MemberSpelling>,
        style: Option<&NamingStyle>,
    ) {
        self.written.push(name);
        let declared = owner
            .and_then(|spelling| spelling.range(name).map(|range| (spelling.clone(), range)))
            .or_else(|| {
                bus_members(name).map(|(bus, range)| {
                    (
                        MemberSpelling {
                            prefix: format!("{bus}["),
                            suffix: "]".into(),
                        },
                        range,
                    )
                })
            })
            .or_else(|| style?.explicit_member(name));
        if let Some((spelling, range)) = declared {
            self.members.entry(spelling).or_default().push(range);
        }
    }

    fn has(&self, name: &str) -> bool {
        self.written.contains(&name)
            || self.members.iter().any(|(spelling, ranges)| {
                spelling
                    .range(name)
                    .is_some_and(|wanted| Self::covered(ranges, wanted))
            })
    }

    /// Walk the declarations in order so even a very wide query needs no
    /// enumeration of individual members.
    fn covered(ranges: &[RangeInclusive<i128>], wanted: RangeInclusive<i128>) -> bool {
        let mut next = *wanted.start();
        for range in ranges {
            if *range.start() > next {
                return false;
            }
            if *range.end() >= *wanted.end() {
                return true;
            }
            if *range.end() >= next {
                next = range.end() + 1;
            }
        }
        false
    }
}

/// The fixed parts of a member name once the owning bus is known.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct MemberSpelling {
    prefix: String,
    suffix: String,
}

impl MemberSpelling {
    fn range(&self, name: &str) -> Option<RangeInclusive<i128>> {
        member_range(
            name.strip_prefix(&self.prefix)?
                .strip_suffix(&self.suffix)?,
        )
    }
}

/// What a cell needs to read the buses in it: the `type` groups of its
/// library and the library's `bus_naming_style`.
struct Buses {
    /// The `type` groups of the library, in file order.
    types: Vec<BusType>,
    /// How the library spells a bus member, or `None` when it declares a
    /// `bus_naming_style` that is not one: no bus then has members by number.
    style: Option<NamingStyle>,
}

impl Buses {
    fn of(library: &Group<'_>) -> Self {
        Self {
            types: BusType::collect(&library.items),
            style: NamingStyle::of(library),
        }
    }
}

/// A `type` group: the members a bus of that type has (Liberty Reference
/// Manual R-2020.09, ch. 1, "Library Group Description and Syntax", "type
/// Group").
///
/// Only what names the members is read: `base_type` and `data_type` are not
/// looked at. An unreadable member attribute leaves the type without an
/// implicit interval.
struct BusType {
    name: String,
    numbers: Option<RangeInclusive<i128>>,
}

impl BusType {
    /// The `type` groups among `items`, in file order.
    fn collect(items: &[Item<'_>]) -> Vec<Self> {
        items
            .iter()
            .filter_map(|item| match item {
                Item::Group(group) if group.name == "type" => Some(Self::from_group(group)),
                _ => None,
            })
            .collect()
    }

    /// The group as written, each attribute taken at its first occurrence.
    fn from_group(group: &Group<'_>) -> Self {
        Self {
            name: group.args.first().map_or("", Value::unquoted).to_owned(),
            numbers: Self::numbers(&group.items),
        }
    }

    /// The explicit endpoints set the interval. With no last endpoint, use
    /// the width and direction (ch. 1, "type Group", Examples 11 and 12).
    fn numbers(items: &[Item<'_>]) -> Option<RangeInclusive<i128>> {
        let value = |attribute| written(items, attribute).ok();
        let from: i64 = value("bit_from")?.unwrap_or("0").parse().ok()?;
        let width: i64 = value("bit_width")?.unwrap_or("1").parse().ok()?;
        let downto: bool = value("downto")?.unwrap_or("false").parse().ok()?;
        if width < 1 {
            return None;
        }
        let to = match value("bit_to")? {
            Some(text) => text.parse().ok()?,
            None if downto => from.checked_sub(width - 1)?,
            None => from.checked_add(width - 1)?,
        };
        Some(i128::from(from.min(to))..=i128::from(from.max(to)))
    }
}

/// The library's `bus_naming_style`: how the name of a bus and a member's
/// number spell the member's name (Liberty Reference Manual R-2020.09, ch. 1,
/// "Library Group Description and Syntax", "bus_naming_style Simple
/// Attribute").
#[derive(Debug, Clone, PartialEq)]
struct NamingStyle {
    /// What comes before the first of the bus name and the member number.
    before: String,
    /// Whether the bus name comes first.
    bus_first: bool,
    /// What comes between them.
    between: String,
    /// What comes after them both.
    after: String,
}

impl NamingStyle {
    /// The style of a library that declares none: member 1 of bus `A` is
    /// `A[1]`.
    const DEFAULT: &'static str = "%s[%d]";

    /// The style the `library` group declares, the default when it declares
    /// none, or `None` when it declares one the manual does not allow.
    fn of(library: &Group<'_>) -> Option<Self> {
        Self::parse(
            written(&library.items, "bus_naming_style")
                .ok()?
                .unwrap_or(Self::DEFAULT),
        )
    }

    fn for_bus(&self, bus: &str) -> MemberSpelling {
        if self.bus_first {
            MemberSpelling {
                prefix: format!("{}{bus}{}", self.before, self.between),
                suffix: self.after.clone(),
            }
        } else {
            MemberSpelling {
                prefix: self.before.clone(),
                suffix: format!("{}{bus}{}", self.between, self.after),
            }
        }
    }

    /// Bundle members may name a bus other than the enclosing group. Find
    /// the number field in the explicit declaration using the same literals
    /// as a typed bus. Prefer the longest valid index (a minus sign can
    /// also occur in the separator).
    fn explicit_member(&self, name: &str) -> Option<(MemberSpelling, RangeInclusive<i128>)> {
        let body = name.strip_prefix(&self.before)?.strip_suffix(&self.after)?;
        // At most two signed u64 magnitudes and a colon fit the field.
        // Limit the candidate splits independently of the bus name's length.
        const INDEX_LEN: usize = 1 + (u64::MAX.ilog10() as usize + 1);
        let max_len = body.len().min(2 * INDEX_LEN + 1);
        (1..=max_len).rev().find_map(|len| {
            let (bus, field) = if self.bus_first {
                let (prefix, field) = body.split_at_checked(body.len() - len)?;
                (prefix.strip_suffix(&self.between)?, field)
            } else {
                let (field, suffix) = body.split_at_checked(len)?;
                (suffix.strip_prefix(&self.between)?, field)
            };
            if bus.is_empty() {
                return None;
            }
            let range = member_range(field)?;
            Some((self.for_bus(bus), range))
        })
    }

    /// The style `text` names, when it follows the manual's rule: one `%s`
    /// and one `%d`, a nonnumeric character between them, and no colon.
    fn parse(text: &str) -> Option<Self> {
        let (before, rest) = text.split_once('%')?;
        let first = rest.get(..1)?;
        let rest = &rest[1..];
        let (between, rest) = rest.split_once('%')?;
        let second = rest.get(..1)?;
        let rest = &rest[1..];
        let bus_first = match (first, second) {
            ("s", "d") => true,
            ("d", "s") => false,
            _ => return None,
        };
        // The manual lists braces and shows square brackets in the default.
        let literal = |byte: u8| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'_' | b'-' | b'{' | b'}' | b'[' | b']' | b'(' | b')')
        };
        if !before
            .bytes()
            .chain(between.bytes())
            .chain(rest.bytes())
            .all(literal)
        {
            return None;
        }
        // "At least one nonnumeric character in between".
        if between.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        Self {
            before: before.to_owned(),
            bus_first,
            between: between.to_owned(),
            after: rest.to_owned(),
        }
        .into()
    }
}

/// Preserve the distinction between an omitted bus attribute (which may
/// have a default) and one written in an unreadable form. As before, the
/// first declaration supplies its value.
fn written<'a>(items: &[Item<'a>], name: &str) -> Result<Option<&'a str>, ()> {
    for item in items {
        match item {
            Item::Attr(attr) if attr.name == name => return Ok(Some(attr.value.unquoted())),
            Item::ComplexAttr(attr) if attr.name == name => return Err(()),
            Item::Group(group) if group.name == name => return Err(()),
            _ => {}
        }
    }
    Ok(None)
}

/// A `leakage_power` group of a cell: what the cell leaks in the state its
/// `when` selects.
///
/// The model records what the file says and fills in no default. The other
/// attributes the format gives the group, `power_level` and `mode`, are not
/// read.
#[derive(Debug, Clone, PartialEq)]
pub struct LeakagePower {
    /// The `value` attribute, in watts.
    pub value: f64,
    /// The `when` attribute: the condition as written, interpreted by
    /// nothing here.
    pub when: Option<String>,
    /// The `related_pg_pin` attribute.
    pub related_pg_pin: Option<String>,
}

impl LeakagePower {
    fn from_group(group: &Group<'_>, units: Units) -> Result<Self, LibertyError> {
        const GROUP: &str = "leakage_power";
        let value = match simple(&group.items, "value")? {
            Some(attr) => number(units.power, &attr.value)?,
            None => {
                return Err(LibertyError::MissingAttribute {
                    group: GROUP,
                    attribute: "value",
                    span: group.name_span,
                })
            }
        };
        Ok(Self {
            value,
            when: text(&group.items, "when")?,
            related_pg_pin: text(&group.items, "related_pg_pin")?,
        })
    }
}

/// A `pin` group.
#[derive(Debug, Clone, PartialEq)]
pub struct Pin {
    /// The name in `pin ( name )`.
    pub name: String,
    /// The `direction` attribute.
    pub direction: Direction,
    /// Whether the `clock` attribute is true: the pin is declared a clock.
    pub clock: bool,
    /// The `function` attribute: the value of the pin in terms of the cell's
    /// pins and the state variables of its `ff` and `latch` groups.
    pub function: Option<Expr>,
    /// Whether the pin states a `three_state` attribute: its `function` is
    /// then not the whole of its value.
    pub tristate: bool,
    /// Whether `clock_gate_enable_pin` or `clock_gate_test_pin` is true: an
    /// enable of an integrated clock gate.
    pub clock_gate_enable: bool,
    /// The Boolean condition under which the output is high impedance.
    pub three_state: Option<Expr>,
    /// The `capacitance` attribute, in femtofarads.
    pub capacitance: Option<f64>,
    /// The `rise_capacitance` attribute, in femtofarads.
    pub rise_capacitance: Option<f64>,
    /// The `fall_capacitance` attribute, in femtofarads.
    pub fall_capacitance: Option<f64>,
    /// The `max_transition` attribute, in picoseconds.
    pub max_transition: Option<f64>,
    /// The `max_capacitance` attribute, in femtofarads.
    pub max_capacitance: Option<f64>,
    /// The `max_fanout` attribute: the largest sum of fanout loads the pin
    /// may drive, a dimensionless number.
    pub max_fanout: Option<f64>,
    /// The `fanout_load` attribute: what the pin counts for at its driver,
    /// a dimensionless number.
    pub fanout_load: Option<f64>,
    /// The `min_pulse_width_high` attribute, in picoseconds: the least time
    /// the pin may stay high.
    pub min_pulse_width_high: Option<f64>,
    /// The `min_pulse_width_low` attribute, in picoseconds: the least time
    /// the pin may stay low.
    pub min_pulse_width_low: Option<f64>,
    /// The `min_period` attribute, in picoseconds: the least clock period at
    /// the pin.
    pub min_period: Option<f64>,
    /// The `min_pulse_width` groups of the pin, in file order.
    pub min_pulse_width: Vec<MinPulseWidth>,
    /// The `minimum_period` groups of the pin, in file order.
    pub minimum_period: Vec<MinimumPeriod>,
    /// The `related_power_pin` attribute: the supply pin that powers this
    /// signal pin.
    pub related_power_pin: Option<String>,
    /// The `related_ground_pin` attribute.
    pub related_ground_pin: Option<String>,
    /// The `timing` groups of the pin, in file order.
    pub timing: Vec<TimingArc>,
    /// The `internal_power` groups of the pin, in file order.
    pub internal_power: Vec<InternalPower>,
}

impl Pin {
    /// The arc's sense before case analysis. A three-state control arc
    /// without an explicit sense uses the polarity of the control in the
    /// high-impedance condition. If it is absent from that expression
    /// there is no edge. An ordinary arc keeps its stated sense.
    pub(crate) fn arc_sense(&self, arc: &TimingArc) -> Option<Option<TimingSense>> {
        if arc.timing_sense.is_some()
            || !arc
                .timing_type
                .is_some_and(TimingType::is_three_state_control)
        {
            return Some(arc.timing_sense);
        }
        let (Some(condition), Some(related)) = (&self.three_state, &arc.related_pin) else {
            return Some(None);
        };
        let (positive, negative) = condition.polarities(related);
        // A disable enters high impedance. An enable leaves it.
        let edges = if arc.timing_type == Some(TimingType::ThreeStateDisable) {
            (positive, negative)
        } else {
            (negative, positive)
        };
        Some(Some(match edges {
            (true, false) => TimingSense::PositiveUnate,
            (false, true) => TimingSense::NegativeUnate,
            (true, true) => TimingSense::NonUnate,
            (false, false) => return None,
        }))
    }

    /// Table 1 of the Liberty Reference Manual R-2020.09 assigns the three
    /// library-wide maximum drive limits to output pins.
    fn output_default(&self, limit: Option<f64>) -> Option<f64> {
        limit.filter(|_| self.direction == Direction::Output)
    }

    fn from_group(
        group: &Group<'_>,
        units: Units,
        templates: Templates<'_>,
        names: &Names<'_>,
    ) -> Result<Self, LibertyError> {
        const GROUP: &str = "pin";
        let at = group.name_span;
        let name = group_name(group, GROUP)?.to_owned();
        let direction = keyword(&group.items, "direction", Direction::from_name)?.ok_or(
            LibertyError::MissingAttribute {
                group: GROUP,
                attribute: "direction",
                span: at,
            },
        )?;
        let function = expression(&group.items, "function", names)?;
        let three_state = attribute(&group.items, "three_state")?;
        let mut timing = Vec::new();
        let mut internal_power = Vec::new();
        let mut min_pulse_width = Vec::new();
        let mut minimum_period = Vec::new();
        for item in &group.items {
            if let Item::Group(group) = item {
                match group.name {
                    "min_pulse_width" => {
                        min_pulse_width.push(MinPulseWidth::from_group(group, units)?)
                    }
                    "minimum_period" => {
                        minimum_period.push(MinimumPeriod::from_group(group, units)?)
                    }
                    "timing" => timing.push(TimingArc::from_group(group, units, templates)?),
                    "internal_power" => {
                        internal_power.push(InternalPower::from_group(group, units, templates)?)
                    }
                    _ => {}
                }
            }
        }
        Ok(Self {
            name,
            direction,
            clock: keyword(&group.items, "clock", |value| value.parse().ok())?.unwrap_or(false),
            function,
            clock_gate_enable: ["clock_gate_enable_pin", "clock_gate_test_pin"]
                .into_iter()
                .try_fold(false, |found, name| {
                    keyword(&group.items, name, |value| value.parse().ok())
                        .map(|value| found || value.unwrap_or(false))
                })?,
            tristate: three_state.is_some(),
            three_state: match three_state {
                Some(Attribute::Simple(attr)) => Some(parsed(attr, "three_state", names)?),
                _ => None,
            },
            capacitance: optional(&group.items, "capacitance", units.capacitance)?,
            rise_capacitance: optional(&group.items, "rise_capacitance", units.capacitance)?,
            fall_capacitance: optional(&group.items, "fall_capacitance", units.capacitance)?,
            max_transition: optional(&group.items, "max_transition", units.time)?,
            max_capacitance: optional(&group.items, "max_capacitance", units.capacitance)?,
            max_fanout: optional(&group.items, "max_fanout", Scale::IDENTITY)?,
            fanout_load: optional(&group.items, "fanout_load", Scale::IDENTITY)?,
            min_pulse_width_high: optional(&group.items, "min_pulse_width_high", units.time)?,
            min_pulse_width_low: optional(&group.items, "min_pulse_width_low", units.time)?,
            min_period: optional(&group.items, "min_period", units.time)?,
            min_pulse_width,
            minimum_period,
            related_power_pin: text(&group.items, "related_power_pin")?,
            related_ground_pin: text(&group.items, "related_ground_pin")?,
            timing,
            internal_power,
        })
    }
}

/// A `min_pulse_width` group of a pin (Liberty Reference Manual, "pin Group
/// Description and Syntax", "min_pulse_width Group").
#[derive(Debug, Clone, PartialEq)]
pub struct MinPulseWidth {
    /// The `constraint_high` attribute, in picoseconds.
    pub constraint_high: Option<f64>,
    /// The `constraint_low` attribute, in picoseconds.
    pub constraint_low: Option<f64>,
    /// The `when` condition, as written.
    pub when: Option<String>,
}

impl MinPulseWidth {
    fn from_group(group: &Group<'_>, units: Units) -> Result<Self, LibertyError> {
        Ok(Self {
            constraint_high: optional(&group.items, "constraint_high", units.time)?,
            constraint_low: optional(&group.items, "constraint_low", units.time)?,
            when: text(&group.items, "when")?,
        })
    }
}

/// A `minimum_period` group of a pin (Liberty Reference Manual, "pin Group
/// Description and Syntax", "minimum_period Group").
#[derive(Debug, Clone, PartialEq)]
pub struct MinimumPeriod {
    /// The `constraint` attribute, in picoseconds.
    pub constraint: Option<f64>,
    /// The `when` condition, as written.
    pub when: Option<String>,
}

impl MinimumPeriod {
    fn from_group(group: &Group<'_>, units: Units) -> Result<Self, LibertyError> {
        Ok(Self {
            constraint: optional(&group.items, "constraint", units.time)?,
            when: text(&group.items, "when")?,
        })
    }
}

/// A `pg_pin` group of a cell: one supply pin (Liberty Reference Manual
/// R-2020.09, ch. 2, "pg_pin Group").
#[derive(Debug, Clone, PartialEq)]
pub struct PgPin {
    /// The name in `pg_pin ( name )`.
    pub name: String,
    /// The `pg_type` attribute, such as `primary_power`.
    pub pg_type: Option<String>,
    /// The `voltage_name` attribute.
    pub voltage_name: Option<String>,
}

/// An `ff` group of a cell: one flip-flop, single-stage or master-slave, and
/// the two names its state is known by (Liberty Reference Manual R-2020.09,
/// ch. 2, "cell and model Group Description and Syntax", "ff Group").
///
/// The format requires `clocked_on` and `next_state`; every other attribute
/// is optional (Liberty User Guide R-2020.09, vol. 1, ch. 5, "Defining
/// Sequential Cells", "Using the ff Group"). The `power_down_function`
/// attribute is not read.
#[derive(Debug, Clone, PartialEq)]
pub struct FlipFlop {
    /// The first name in `ff ( variable1, variable2 )`: the state of the
    /// noninverting output, the 1-bit storage of the flip-flop.
    pub variable1: String,
    /// The second name in `ff ( variable1, variable2 )`: the state of the
    /// inverting output.
    pub variable2: String,
    /// The `clocked_on` attribute: the expression whose active transition
    /// clocks the flip-flop.
    pub clocked_on: Expr,
    /// The `clocked_on_also` attribute: the second-stage clock of a
    /// master-slave flip-flop.
    pub clocked_on_also: Option<Expr>,
    /// The `next_state` attribute: what `variable1` takes at that transition.
    pub next_state: Expr,
    /// The `clear` attribute: the active value of the asynchronous clear.
    pub clear: Option<Expr>,
    /// The `preset` attribute: the active value of the asynchronous preset.
    pub preset: Option<Expr>,
    /// The `clear_preset_var1` attribute: what `variable1` is while clear
    /// and preset are both active.
    pub clear_preset_var1: Option<ClearPreset>,
    /// The `clear_preset_var2` attribute: what `variable2` is while clear
    /// and preset are both active.
    pub clear_preset_var2: Option<ClearPreset>,
}

impl FlipFlop {
    fn from_group(group: &Group<'_>, names: &Names<'_>) -> Result<Self, LibertyError> {
        const GROUP: &str = "ff";
        let at = group.name_span;
        let (variable1, variable2) = state_variables(group, GROUP)?;
        let missing = |attribute: &'static str| LibertyError::MissingAttribute {
            group: GROUP,
            attribute,
            span: at,
        };
        let clocked_on =
            expression(&group.items, "clocked_on", names)?.ok_or_else(|| missing("clocked_on"))?;
        let next_state =
            expression(&group.items, "next_state", names)?.ok_or_else(|| missing("next_state"))?;
        let reset = reset(&group.items, GROUP, at, names)?;
        Ok(Self {
            variable1,
            variable2,
            clocked_on,
            clocked_on_also: expression(&group.items, "clocked_on_also", names)?,
            next_state,
            clear: reset.clear,
            preset: reset.preset,
            clear_preset_var1: reset.clear_preset_var1,
            clear_preset_var2: reset.clear_preset_var2,
        })
    }
}

/// A `latch` group of a cell: one level-sensitive memory element and the two
/// names its state is known by (Liberty Reference Manual R-2020.09, ch. 2,
/// "cell and model Group Description and Syntax", "latch Group").
///
/// `enable` and `data_in` are optional: the format gives them together or
/// not at all, and an SR latch has neither.
#[derive(Debug, Clone, PartialEq)]
pub struct Latch {
    /// The first name in `latch ( variable1, variable2 )`: the state of the
    /// noninverting output, the 1-bit storage of the latch.
    pub variable1: String,
    /// The second name in `latch ( variable1, variable2 )`: the state of the
    /// inverting output.
    pub variable2: String,
    /// The `enable` attribute: the state of the enable input.
    pub enable: Option<Expr>,
    /// The `enable_also` attribute: the second-stage enable of a latch.
    pub enable_also: Option<Expr>,
    /// The `data_in` attribute: the state of the data input.
    pub data_in: Option<Expr>,
    /// The `clear` attribute: the active value of the asynchronous clear.
    pub clear: Option<Expr>,
    /// The `preset` attribute: the active value of the asynchronous preset.
    pub preset: Option<Expr>,
    /// The `clear_preset_var1` attribute: what `variable1` is while clear
    /// and preset are both active.
    pub clear_preset_var1: Option<ClearPreset>,
    /// The `clear_preset_var2` attribute: what `variable2` is while clear
    /// and preset are both active.
    pub clear_preset_var2: Option<ClearPreset>,
}

impl Latch {
    fn from_group(group: &Group<'_>, names: &Names<'_>) -> Result<Self, LibertyError> {
        const GROUP: &str = "latch";
        let at = group.name_span;
        let (variable1, variable2) = state_variables(group, GROUP)?;
        let enable = paired(&group.items, GROUP, "enable", "data_in", names)?;
        let data_in = paired(&group.items, GROUP, "data_in", "enable", names)?;
        let reset = reset(&group.items, GROUP, at, names)?;
        Ok(Self {
            variable1,
            variable2,
            enable,
            enable_also: expression(&group.items, "enable_also", names)?,
            data_in,
            clear: reset.clear,
            preset: reset.preset,
            clear_preset_var1: reset.clear_preset_var1,
            clear_preset_var2: reset.clear_preset_var2,
        })
    }
}

/// What a state variable of an `ff` or `latch` group is while the clear and
/// preset inputs are both active: the `clear_preset_var1` and
/// `clear_preset_var2` attributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearPreset {
    /// `L`: low.
    Low,
    /// `H`: high.
    High,
    /// `N`: no change.
    NoChange,
    /// `T`: the current value, toggled.
    Toggle,
    /// `X`: unknown.
    Unknown,
}

impl ClearPreset {
    /// The value that a `clear_preset_var1` or `clear_preset_var2` attribute
    /// names.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "L" => Self::Low,
            "H" => Self::High,
            "N" => Self::NoChange,
            "T" => Self::Toggle,
            "X" => Self::Unknown,
            _ => return None,
        })
    }
}

/// The two names in `ff ( variable1, variable2 )` or
/// `latch ( variable1, variable2 )`, which the format requires both of.
fn state_variables(
    group: &Group<'_>,
    kind: &'static str,
) -> Result<(String, String), LibertyError> {
    let invalid = |span| LibertyError::StateVariables { group: kind, span };
    let [first, second] = group.args.as_slice() else {
        return Err(invalid(group.name_span));
    };
    let (normal, inverted) = (first.unquoted(), second.unquoted());
    if normal.is_empty() {
        return Err(invalid(first.span));
    }
    if inverted.is_empty() || normal == inverted {
        return Err(invalid(second.span));
    }
    Ok((normal.to_owned(), inverted.to_owned()))
}

/// The attributes that an `ff` and a `latch` group share: their asynchronous
/// inputs, and what the state becomes when both are active.
struct Reset {
    clear: Option<Expr>,
    preset: Option<Expr>,
    clear_preset_var1: Option<ClearPreset>,
    clear_preset_var2: Option<ClearPreset>,
}

/// Reads them with the rules the format puts on them (Liberty Reference
/// Manual R-2020.09, ch. 2, "ff Group" and "latch Group"): a `clear` and a
/// `preset` together need the value of at least one state variable for when
/// both are active, and such a value needs both inputs.
fn reset(
    items: &[Item<'_>],
    group: &'static str,
    at: Span,
    names: &Names<'_>,
) -> Result<Reset, LibertyError> {
    let clear = simple(items, "clear")?;
    let preset = simple(items, "preset")?;
    let clear_preset_var1 = keyword(items, "clear_preset_var1", ClearPreset::from_name)?;
    let clear_preset_var2 = keyword(items, "clear_preset_var2", ClearPreset::from_name)?;
    // The first of the two values that is given, for the error that needs it.
    let value = simple(items, "clear_preset_var1")?.or(simple(items, "clear_preset_var2")?);
    let missing = |attribute: &'static str, span: Span| LibertyError::MissingAttribute {
        group,
        attribute,
        span,
    };
    match (clear, preset, value) {
        // Both inputs are given: what at least one state variable becomes
        // when both are active must be given too.
        (Some(_), Some(_), None) => return Err(missing("clear_preset_var1", at)),
        // A value is for both inputs active at once, so both must be given.
        (None, _, Some(value)) => return Err(missing("clear", value.span)),
        (_, None, Some(value)) => return Err(missing("preset", value.span)),
        _ => {}
    }
    Ok(Reset {
        clear: clear.map(|attr| parsed(attr, "clear", names)).transpose()?,
        preset: preset
            .map(|attr| parsed(attr, "preset", names))
            .transpose()?,
        clear_preset_var1,
        clear_preset_var2,
    })
}

/// The expression attribute `name`, which the format gives together with
/// `partner` or not at all: one without the other is the error for the one
/// that is missing, at the one that is there.
fn paired(
    items: &[Item<'_>],
    group: &'static str,
    name: &'static str,
    partner: &'static str,
    names: &Names<'_>,
) -> Result<Option<Expr>, LibertyError> {
    let value = expression(items, name, names)?;
    if let Some(attr) = simple(items, name)? {
        if simple(items, partner)?.is_none() {
            return Err(LibertyError::MissingAttribute {
                group,
                attribute: partner,
                span: attr.span,
            });
        }
    }
    Ok(value)
}

/// The simple attribute `name` of `items` as an expression, when the group
/// gives it.
fn expression(
    items: &[Item<'_>],
    name: &'static str,
    names: &Names<'_>,
) -> Result<Option<Expr>, LibertyError> {
    simple(items, name)?
        .map(|attr| parsed(attr, name, names))
        .transpose()
}

/// A simple attribute `name` as a boolean expression, in which every name is
/// a pin of the cell, a member of one of its `bus` or `bundle` groups, or a
/// state variable of one of its `ff` or `latch` groups.
fn parsed(attr: &Attr<'_>, name: &'static str, names: &Names<'_>) -> Result<Expr, LibertyError> {
    let value = &attr.value;
    // The first character of a string value sits after its opening quote.
    let quote = usize::from(value.kind == ValueKind::String);
    let origin = Pos {
        line: value.span.start.line,
        col: value.span.start.col + quote,
        offset: value.span.start.offset + quote,
    };
    let parsed =
        Expr::read(value.unquoted(), origin).map_err(|source| LibertyError::Expression {
            attribute: name,
            source,
        })?;
    for (span, text) in &parsed.names {
        if !names.has(text) {
            return Err(LibertyError::UnknownName {
                text: (*text).to_owned(),
                span: *span,
            });
        }
    }
    Ok(parsed.expr)
}

/// An `internal_power` group of a pin: the energy the cell consumes inside
/// per transition at the pin.
///
/// The tables hold an energy per transition, in femtojoules, over the
/// variables their templates name. As with a [`TimingArc`], the model records
/// what the file says and fills in no default: every attribute and every
/// table is optional, and the other attributes the format gives the group are
/// not read.
///
/// # Examples
///
/// ```
/// use chronos::liberty::{parse, Library, PowerTable};
///
/// let src = r#"
///   library (demo) {
///     time_unit : "1ns";
///     capacitive_load_unit (1, pf);
///     voltage_unit : "1V";
///     current_unit : "1mA";
///     pulling_resistance_unit (1, kohm);
///     leakage_power_unit : "nW";
///     power_lut_template (p) {
///       variable_1 : input_transition_time;
///       variable_2 : total_output_net_capacitance;
///       index_1 ("0.010, 0.100");
///       index_2 ("0.010, 0.200");
///     }
///     cell (inv) {
///       cell_leakage_power : 0.42;
///       pin (A) { direction : input; capacitance : 0.002; }
///       pin (Y) {
///         direction : output;
///         internal_power () {
///           related_pin : "A";
///           rise_power (p) {
///             values ("0.0011, 0.0019", "0.0012, 0.0020");
///           }
///           fall_power (scalar) { values ("0.0017"); }
///         }
///       }
///     }
///   }
/// "#;
///
/// let library = Library::from_ast(&parse(src)?)?;
/// let inv = library.cell("inv").expect("the library has the cell");
/// // 0.42 nW of leakage.
/// assert_eq!(inv.cell_leakage_power, Some(4.2e-10));
///
/// let power = &inv.pin("Y").expect("the cell has the pin").internal_power[0];
/// // The pJ of a 1 V, 1 pF library are 1000 fJ each.
/// let PowerTable::Table(rise) = power.rise_power.as_ref().expect("a rise_power") else {
///     panic!("rise_power is a table over two variables")
/// };
/// assert_eq!(rise.eval(100.0, 200.0), 2.0);
/// assert_eq!(power.fall_power.as_ref().expect("a fall_power").eval(0.0, 0.0), 1.7);
/// # Ok::<(), chronos::liberty::LibertyError>(())
/// ```
#[derive(Debug, Default, Clone, PartialEq)]
pub struct InternalPower {
    /// The `related_pin` attribute, as written: one pin, or a list of pins.
    pub related_pin: Option<String>,
    /// The `related_pg_pin` attribute.
    pub related_pg_pin: Option<String>,
    /// The `when` attribute: the condition as written, interpreted by
    /// nothing here.
    pub when: Option<String>,
    /// The `rise_power` table: the energy of a rising transition at the pin.
    pub rise_power: Option<PowerTable>,
    /// The `fall_power` table: the energy of a falling transition.
    pub fall_power: Option<PowerTable>,
    /// The `power` table, for a pin whose two transitions consume the same
    /// energy.
    pub power: Option<PowerTable>,
}

impl InternalPower {
    fn from_group(
        group: &Group<'_>,
        units: Units,
        templates: Templates<'_>,
    ) -> Result<Self, LibertyError> {
        let mut power = Self {
            related_pin: related_pin(&group.items)?,
            related_pg_pin: text(&group.items, "related_pg_pin")?,
            when: text(&group.items, "when")?,
            ..Self::default()
        };
        for item in &group.items {
            let Item::Group(table) = item else {
                continue;
            };
            let Some(TableKind::Power(kind)) = TableKind::from_name(table.name) else {
                continue;
            };
            let slot = match kind {
                PowerTableKind::Rise => &mut power.rise_power,
                PowerTableKind::Fall => &mut power.fall_power,
                PowerTableKind::Both => &mut power.power,
            };
            if slot.is_some() {
                return Err(LibertyError::DuplicateName {
                    group: "internal_power",
                    name: kind.name().to_owned(),
                    span: table.name_span,
                });
            }
            *slot = Some(PowerTable::from_group(table, kind, units, templates)?);
        }
        Ok(power)
    }
}

/// A table of an [`InternalPower`] group: the energy, in femtojoules, of one
/// transition at the pin.
#[derive(Debug, Clone, PartialEq)]
pub enum PowerTable {
    /// The one value of a table that names the predefined `scalar` template.
    /// An explicit `index_1` with one finite point also reads as a scalar.
    Scalar(f64),
    /// A table over one or two variables.
    Table(Table),
}

impl PowerTable {
    /// Reads a power table group, `kind` saying which of the three it is.
    fn from_group(
        group: &Group<'_>,
        kind: PowerTableKind,
        units: Units,
        templates: Templates<'_>,
    ) -> Result<Self, LibertyError> {
        let kind = TableKind::Power(kind);
        let reference = reference(group, kind)?;
        if let Some(span) = third_axis(&group.items) {
            return Err(LibertyError::ThirdPowerAxis { span });
        }
        if reference.unquoted() == SCALAR {
            return Ok(Self::Scalar(scalar(group, kind, units)?));
        }
        Ok(Self::Table(Table::from_reference(
            group, reference, kind, units, templates,
        )?))
    }

    /// The NLDM table, or `None` for the one value of a `scalar` table.
    pub fn table(&self) -> Option<&Table> {
        match self {
            Self::Scalar(_) => None,
            Self::Table(table) => Some(table),
        }
    }

    /// The energy at `x` along the first axis and `y` along the second, both
    /// in canonical units.
    ///
    /// A one-dimensional table reads `x` alone, and a `scalar` table reads
    /// neither. Between axis points the value is interpolated and beyond them
    /// extrapolated, as [`Table::eval`] does.
    pub fn eval(&self, x: f64, y: f64) -> f64 {
        match self {
            Self::Scalar(value) => *value,
            Self::Table(table) => table.eval(x, y),
        }
    }
}

/// A `timing` group: one timing arc from a related pin to the pin it sits on.
///
/// The model records what the file says and fills in no default: every
/// attribute and every table is optional. The tables are in canonical units,
/// picoseconds, with their axes taken from the table itself or from its
/// template; one that names the predefined `scalar` template keeps its one
/// value alone. An arc of a `timing_type` the analysis does not time, such
/// as `max_clock_tree_path`, is read like any other: it
/// keeps its type and its tables, and the graph alone decides what it does
/// with them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TimingArc {
    /// The `related_pin` attribute.
    pub related_pin: Option<String>,
    /// The `timing_sense` attribute.
    pub timing_sense: Option<TimingSense>,
    /// The `timing_type` attribute.
    pub timing_type: Option<TimingType>,
    /// The `when` attribute: the state of the cell's other pins in which the
    /// arc applies. One that is not an expression of the `function` grammar is
    /// read as a condition that nothing decides.
    pub when: Option<Expr>,
    /// The `cell_rise` table.
    pub cell_rise: Option<Table>,
    /// The `cell_fall` table.
    pub cell_fall: Option<Table>,
    /// The `rise_transition` table.
    pub rise_transition: Option<Table>,
    /// The `fall_transition` table.
    pub fall_transition: Option<Table>,
    /// The `rise_constraint` table.
    pub rise_constraint: Option<Table>,
    /// The `fall_constraint` table.
    pub fall_constraint: Option<Table>,
}

impl TimingArc {
    fn from_group(
        group: &Group<'_>,
        units: Units,
        templates: Templates<'_>,
    ) -> Result<Self, LibertyError> {
        let mut arc = Self {
            related_pin: related_pin(&group.items)?,
            timing_sense: keyword(&group.items, "timing_sense", TimingSense::from_name)?,
            timing_type: keyword(&group.items, "timing_type", TimingType::from_name)?,
            // No pin has an empty name, so it stays unknown.
            when: text(&group.items, "when")?
                .map(|when| Expr::parse(&when).unwrap_or_else(|_| Expr::Var(String::new()))),
            ..Self::default()
        };
        for item in &group.items {
            let Item::Group(table) = item else {
                continue;
            };
            let Some(TableKind::Timing(kind)) = TableKind::from_name(table.name) else {
                continue;
            };
            let slot = match kind {
                TimingTable::CellRise => &mut arc.cell_rise,
                TimingTable::CellFall => &mut arc.cell_fall,
                TimingTable::RiseTransition => &mut arc.rise_transition,
                TimingTable::FallTransition => &mut arc.fall_transition,
                TimingTable::RiseConstraint => &mut arc.rise_constraint,
                TimingTable::FallConstraint => &mut arc.fall_constraint,
            };
            if slot.is_some() {
                return Err(LibertyError::DuplicateName {
                    group: "timing",
                    name: kind.name().to_owned(),
                    span: table.name_span,
                });
            }
            *slot = Some(Table::from_group(
                table,
                TableKind::Timing(kind),
                units,
                templates,
            )?);
        }
        Ok(arc)
    }
}

/// The `related_pin` attribute: a simple attribute naming one pin.
fn related_pin(items: &[Item<'_>]) -> Result<Option<String>, LibertyError> {
    match attribute(items, "related_pin")? {
        None => Ok(None),
        Some(Attribute::Simple(attr)) => Ok(Some(attr.value.unquoted().to_owned())),
        Some(Attribute::Complex(attr)) => match attr.values.as_slice() {
            [pin] => Ok(Some(pin.unquoted().to_owned())),
            _ => Err(LibertyError::AttributeForm {
                attribute: "related_pin",
                span: attr.span,
            }),
        },
    }
}

/// The template a table group names: its one argument, or the table's own
/// name when it gives none.
fn reference<'a>(group: &Group<'a>, kind: TableKind) -> Result<Value<'a>, LibertyError> {
    if group.args.len() > 1 {
        return Err(LibertyError::GroupName {
            group: kind.name(),
            span: group.name_span,
        });
    }
    Ok(match group.args.first() {
        Some(name) => *name,
        None => Value {
            kind: ValueKind::Word,
            text: group.name,
            span: group.name_span,
        },
    })
}

/// The simple attribute called `name`, as written without its quotes, when
/// the group gives it.
fn text(items: &[Item<'_>], name: &'static str) -> Result<Option<String>, LibertyError> {
    Ok(simple(items, name)?.map(|attr| attr.value.unquoted().to_owned()))
}

/// The simple attribute called `name` as a number in canonical units, when
/// the group gives it.
fn optional(
    items: &[Item<'_>],
    name: &'static str,
    scale: Scale,
) -> Result<Option<f64>, LibertyError> {
    match simple(items, name)? {
        Some(attr) => number(scale, &attr.value).map(Some),
        None => Ok(None),
    }
}

/// An NLDM table of a timing arc or of an [`InternalPower`] group, in
/// canonical units, picoseconds or femtojoules, with the variables its axes
/// hold.
#[derive(Debug, Clone, PartialEq)]
pub enum Table {
    /// The one value of a timing table that names the predefined `scalar`
    /// template: no axis, and the same value whatever it is read at.
    Scalar(f64),
    /// A table over one variable.
    One {
        /// What the axis holds.
        variable_1: Variable,
        /// The table.
        table: Table1d,
    },
    /// A table over two variables.
    Two {
        /// What the first axis holds.
        variable_1: Variable,
        /// What the second axis holds.
        variable_2: Variable,
        /// The table.
        table: Table2d,
    },
}

impl Table {
    /// Reads a table group, `kind` saying which table it is.
    ///
    /// A group that names the predefined `scalar` template holds one value
    /// and needs no template group.
    fn from_group(
        group: &Group<'_>,
        kind: TableKind,
        units: Units,
        templates: Templates<'_>,
    ) -> Result<Self, LibertyError> {
        let reference = reference(group, kind)?;
        if reference.unquoted() == SCALAR {
            return Ok(Self::Scalar(scalar(group, kind, units)?));
        }
        Self::from_reference(group, reference, kind, units, templates)
    }

    /// Reads a table group that names the template `reference`: its argument,
    /// or its own name when it gives none.
    fn from_reference(
        group: &Group<'_>,
        reference: Value<'_>,
        kind: TableKind,
        units: Units,
        templates: Templates<'_>,
    ) -> Result<Self, LibertyError> {
        let (parsed, template_group) =
            templates.find(kind, reference.unquoted()).ok_or_else(|| {
                LibertyError::MissingTemplate {
                    template: reference.unquoted().to_owned(),
                    table: kind.name(),
                    span: reference.span,
                }
            })?;
        if kind.is_power() {
            if let Some(span) = parsed.third_axis {
                return Err(LibertyError::ThirdPowerAxis { span });
            }
        }
        let template = &parsed.model;
        let at = group.name_span;
        let index_1 = match complex(&group.items, "index_1")? {
            Some(attr) => numbers(units.scale(template.variable_1.quantity()), attr)?,
            None => template.index_1.clone(),
        };
        let (index_2, variable_2) = match (complex(&group.items, "index_2")?, template.variable_2) {
            (Some(attr), Some(variable)) => (
                Some(numbers(units.scale(variable.quantity()), attr)?),
                Some(variable),
            ),
            (None, variable) => (template.index_2.clone(), variable),
            (Some(_), None) => {
                return Err(LibertyError::MissingAttribute {
                    group: template_group,
                    attribute: "variable_2",
                    span: reference.span,
                })
            }
        };
        let values = complex(&group.items, "values")?.ok_or(LibertyError::MissingAttribute {
            group: kind.name(),
            attribute: "values",
            span: at,
        })?;
        let at = TableAt {
            kind,
            name: at,
            values: values.span,
        };
        let values = numbers(kind.scale(units), values)?;
        match (index_2, variable_2) {
            (None, _) => Self::one(template.variable_1, index_1, values, at),
            (Some(index_2), Some(variable_2)) => Self::two(
                template.variable_1,
                variable_2,
                index_1,
                index_2,
                values,
                at,
            ),
            (Some(_), None) => Err(LibertyError::MissingAttribute {
                group: template_group,
                attribute: "variable_2",
                span: reference.span,
            }),
        }
    }

    /// Builds the one-dimensional table, reversing the axis when it runs from
    /// high to low.
    fn one(
        variable_1: Variable,
        mut axis: Vec<f64>,
        mut values: Vec<f64>,
        at: TableAt,
    ) -> Result<Self, LibertyError> {
        at.count(axis.len(), &values)?;
        if runs_down(&axis) {
            axis.reverse();
            values.reverse();
        }
        Ok(Self::One {
            variable_1,
            table: Table1d::new(axis, values).map_err(|source| at.invalid(source))?,
        })
    }

    /// Builds the two-dimensional table, reversing each axis that runs from
    /// high to low together with its rows or columns of values.
    fn two(
        variable_1: Variable,
        variable_2: Variable,
        mut axis_1: Vec<f64>,
        mut axis_2: Vec<f64>,
        mut values: Vec<f64>,
        at: TableAt,
    ) -> Result<Self, LibertyError> {
        at.count(axis_1.len().saturating_mul(axis_2.len()), &values)?;
        if runs_down(&axis_1) {
            axis_1.reverse();
            reverse_rows(&mut values, axis_2.len());
        }
        if runs_down(&axis_2) {
            axis_2.reverse();
            for row in values.chunks_exact_mut(axis_2.len()) {
                row.reverse();
            }
        }
        Ok(Self::Two {
            variable_1,
            variable_2,
            table: Table2d::new(axis_1, axis_2, values).map_err(|source| at.invalid(source))?,
        })
    }

    /// What the first axis holds, or `None` for a [`scalar`](Self::Scalar)
    /// table, which has no axis.
    pub fn variable_1(&self) -> Option<Variable> {
        match self {
            Self::One { variable_1, .. } | Self::Two { variable_1, .. } => Some(*variable_1),
            Self::Scalar(_) => None,
        }
    }

    /// What the second axis holds, or `None` for a one-dimensional or a
    /// [`scalar`](Self::Scalar) table.
    pub fn variable_2(&self) -> Option<Variable> {
        match self {
            Self::One { .. } | Self::Scalar(_) => None,
            Self::Two { variable_2, .. } => Some(*variable_2),
        }
    }

    /// The points of the first axis, strictly increasing and in canonical
    /// units; none for a [`scalar`](Self::Scalar) table.
    pub fn axis1(&self) -> &[f64] {
        match self {
            Self::One { table, .. } => table.axis(),
            Self::Two { table, .. } => table.axis1(),
            Self::Scalar(_) => &[],
        }
    }

    /// The points of the second axis, strictly increasing and in canonical
    /// units, or `None` for a one-dimensional or a [`scalar`](Self::Scalar)
    /// table.
    pub fn axis2(&self) -> Option<&[f64]> {
        match self {
            Self::One { .. } | Self::Scalar(_) => None,
            Self::Two { table, .. } => Some(table.axis2()),
        }
    }

    /// The table values, in canonical units. A two-dimensional table keeps
    /// them row by row, one row per point of the first axis; a
    /// [`scalar`](Self::Scalar) table has one.
    pub fn values(&self) -> &[f64] {
        match self {
            Self::One { table, .. } => table.values(),
            Self::Two { table, .. } => table.values(),
            Self::Scalar(value) => std::slice::from_ref(value),
        }
    }

    /// Evaluates the table at `x` along the first axis and `y` along the
    /// second, both in canonical units.
    ///
    /// A one-dimensional table reads `x` alone, and a
    /// [`scalar`](Self::Scalar) table reads neither. Between axis points the
    /// value is interpolated and beyond them extrapolated, as [`Table1d::eval`]
    /// and [`Table2d::eval`] do.
    pub fn eval(&self, x: f64, y: f64) -> f64 {
        match self {
            Self::One { table, .. } => table.eval(x),
            Self::Two { table, .. } => table.eval(x, y),
            Self::Scalar(value) => *value,
        }
    }
}

/// The one value of a table that names the predefined `scalar` template, in
/// the unit of its `kind`. An explicit singleton `index_1` still denotes
/// just one point and has no axis unit to scale.
fn scalar(group: &Group<'_>, kind: TableKind, units: Units) -> Result<f64, LibertyError> {
    if let Some(span) = third_axis(&group.items) {
        return Err(LibertyError::ScalarIndex { span });
    }
    if let Some(index) = complex(&group.items, "index_1")? {
        if numbers(Scale::IDENTITY, index)?.len() != 1 {
            return Err(LibertyError::ScalarIndex { span: index.span });
        }
    }
    if let Some(index) = complex(&group.items, "index_2")? {
        return Err(LibertyError::ScalarIndex { span: index.span });
    }
    let values = complex(&group.items, "values")?.ok_or(LibertyError::MissingAttribute {
        group: kind.name(),
        attribute: "values",
        span: group.name_span,
    })?;
    let span = values.span;
    let values = numbers(kind.scale(units), values)?;
    match values[..] {
        [value] => Ok(value),
        _ => Err(LibertyError::ValueCount {
            expected: 1,
            found: values.len(),
            span,
        }),
    }
}

/// Which of a timing arc's six tables a group holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimingTable {
    CellRise,
    CellFall,
    RiseTransition,
    FallTransition,
    RiseConstraint,
    FallConstraint,
}

impl TimingTable {
    /// The timing table that a group named `name` holds.
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "cell_rise" => Self::CellRise,
            "cell_fall" => Self::CellFall,
            "rise_transition" => Self::RiseTransition,
            "fall_transition" => Self::FallTransition,
            "rise_constraint" => Self::RiseConstraint,
            "fall_constraint" => Self::FallConstraint,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::CellRise => "cell_rise",
            Self::CellFall => "cell_fall",
            Self::RiseTransition => "rise_transition",
            Self::FallTransition => "fall_transition",
            Self::RiseConstraint => "rise_constraint",
            Self::FallConstraint => "fall_constraint",
        }
    }
}

/// Which of an `internal_power` group's three tables a group holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PowerTableKind {
    /// `rise_power`: the energy of a rising transition at the pin.
    Rise,
    /// `fall_power`: the energy of a falling transition at the pin.
    Fall,
    /// `power`: the energy of either transition, for a pin whose two
    /// transitions consume the same.
    Both,
}

impl PowerTableKind {
    /// The power table that a group named `name` holds.
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "rise_power" => Self::Rise,
            "fall_power" => Self::Fall,
            "power" => Self::Both,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Rise => "rise_power",
            Self::Fall => "fall_power",
            Self::Both => "power",
        }
    }
}

/// What a table group holds, which decides the group of the template it names
/// and the unit of its values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableKind {
    /// A table of a timing arc, which names a `lu_table_template` and holds
    /// picoseconds.
    Timing(TimingTable),
    /// A table of an `internal_power` group, which names a
    /// `power_lut_template` and holds femtojoules.
    Power(PowerTableKind),
}

impl TableKind {
    /// The table that a group named `name` holds, of a timing arc or of an
    /// `internal_power` group.
    fn from_name(name: &str) -> Option<Self> {
        TimingTable::from_name(name)
            .map(Self::Timing)
            .or_else(|| PowerTableKind::from_name(name).map(Self::Power))
    }

    fn name(self) -> &'static str {
        match self {
            Self::Timing(table) => table.name(),
            Self::Power(table) => table.name(),
        }
    }

    /// Whether the table is one of an `internal_power` group's.
    fn is_power(self) -> bool {
        matches!(self, Self::Power(_))
    }

    /// The scale of the table's values: time for a timing table, energy for
    /// a power table.
    fn scale(self, units: Units) -> Scale {
        if self.is_power() {
            units.energy()
        } else {
            units.time
        }
    }
}

/// What a table axis holds, which decides the unit its points are written in.
///
/// The first four are names a `lu_table_template` uses (Liberty User Guide,
/// ch. 7, "lu_table_template Group") and the next two those a
/// `power_lut_template` uses (ch. 8, "power_lut_template Group"). The reader
/// takes any of them in a template of either kind. The last is the second
/// axis of a `driver_waveform` template, which the SKY130 libraries declare
/// as a `lu_table_template` beside their timing templates: the voltage at
/// the driving pin as a fraction of the supply, so its points are plain
/// numbers that no library unit scales.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variable {
    /// The transition at the input of the arc.
    InputNetTransition,
    /// The total capacitance of the output net.
    TotalOutputNetCapacitance,
    /// The transition at the constrained pin of a setup or hold check.
    ConstrainedPinTransition,
    /// The transition at the related pin of a setup or hold check.
    RelatedPinTransition,
    /// The transition at the related pin of the arc, or at the pin the
    /// `internal_power` group sits on, as a `power_lut_template` names it.
    InputTransitionTime,
    /// The load of the net of the output that the `internal_power` group's
    /// `equal_or_opposite_output` names, as a `power_lut_template` names it.
    EqualOrOppositeOutputNetCapacitance,
    /// The voltage at a pin as a fraction of the supply voltage, as a
    /// `driver_waveform` template names it. Its points are scaled by no
    /// library unit.
    NormalizedVoltage,
}

impl Variable {
    /// The variable that a `variable_1` or `variable_2` attribute names.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "input_net_transition" => Self::InputNetTransition,
            "total_output_net_capacitance" => Self::TotalOutputNetCapacitance,
            "constrained_pin_transition" => Self::ConstrainedPinTransition,
            "related_pin_transition" => Self::RelatedPinTransition,
            "input_transition_time" => Self::InputTransitionTime,
            "equal_or_opposite_output_net_capacitance" => Self::EqualOrOppositeOutputNetCapacitance,
            "normalized_voltage" => Self::NormalizedVoltage,
            _ => return None,
        })
    }

    /// What the variable measures, and so the unit its axis is written in.
    pub fn quantity(self) -> Quantity {
        match self {
            Self::InputNetTransition
            | Self::ConstrainedPinTransition
            | Self::RelatedPinTransition
            | Self::InputTransitionTime => Quantity::Time,
            Self::TotalOutputNetCapacitance | Self::EqualOrOppositeOutputNetCapacitance => {
                Quantity::Capacitance
            }
            Self::NormalizedVoltage => Quantity::Dimensionless,
        }
    }
}

/// The direction of a pin, the `direction` attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// `input`.
    Input,
    /// `output`.
    Output,
    /// `inout`.
    Inout,
    /// `internal`.
    Internal,
}

impl Direction {
    /// The direction that a `direction` attribute names.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "input" => Self::Input,
            "output" => Self::Output,
            "inout" => Self::Inout,
            "internal" => Self::Internal,
            _ => return None,
        })
    }
}

/// How the output edge of an arc follows its input edge: the `timing_sense`
/// attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimingSense {
    /// `positive_unate`.
    PositiveUnate,
    /// `negative_unate`.
    NegativeUnate,
    /// `non_unate`.
    NonUnate,
}

impl TimingSense {
    /// The sense that a `timing_sense` attribute names.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "positive_unate" => Self::PositiveUnate,
            "negative_unate" => Self::NegativeUnate,
            "non_unate" => Self::NonUnate,
            _ => return None,
        })
    }

    /// The name that a `timing_sense` attribute gives this sense.
    pub fn name(self) -> &'static str {
        match self {
            Self::PositiveUnate => "positive_unate",
            Self::NegativeUnate => "negative_unate",
            Self::NonUnate => "non_unate",
        }
    }
}

/// Declares [`TimingType`] from pairs of a variant and the name Liberty
/// writes for it, so that reading and writing cannot disagree.
macro_rules! timing_types {
    ($($(#[$doc:meta])* $variant:ident => $name:literal,)*) => {
        /// What an arc is: the `timing_type` attribute.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum TimingType {
            $($(#[$doc])* $variant,)*
        }

        impl TimingType {
            /// The type that a `timing_type` attribute names.
            pub fn from_name(name: &str) -> Option<Self> {
                Some(match name {
                    $($name => Self::$variant,)*
                    _ => return None,
                })
            }

            /// The name of the type as Liberty writes it.
            pub(crate) fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }
        }
    };
}

timing_types! {
    /// `combinational`.
    Combinational => "combinational",
    /// `combinational_rise`.
    CombinationalRise => "combinational_rise",
    /// `combinational_fall`.
    CombinationalFall => "combinational_fall",
    /// `three_state_stable`.
    ThreeStateStable => "three_state_stable",
    /// `three_state_rise`.
    ThreeStateRise => "three_state_rise",
    /// `three_state_fall`.
    ThreeStateFall => "three_state_fall",
    /// `three_state_disable`.
    ThreeStateDisable => "three_state_disable",
    /// `three_state_disable_rise`.
    ThreeStateDisableRise => "three_state_disable_rise",
    /// `three_state_disable_fall`.
    ThreeStateDisableFall => "three_state_disable_fall",
    /// `three_state_enable`.
    ThreeStateEnable => "three_state_enable",
    /// `rising_edge`.
    RisingEdge => "rising_edge",
    /// `falling_edge`.
    FallingEdge => "falling_edge",
    /// `setup_rising`.
    SetupRising => "setup_rising",
    /// `setup_falling`.
    SetupFalling => "setup_falling",
    /// `hold_rising`.
    HoldRising => "hold_rising",
    /// `hold_falling`.
    HoldFalling => "hold_falling",
    /// `recovery_rising`.
    RecoveryRising => "recovery_rising",
    /// `recovery_falling`.
    RecoveryFalling => "recovery_falling",
    /// `removal_rising`.
    RemovalRising => "removal_rising",
    /// `removal_falling`.
    RemovalFalling => "removal_falling",
    /// `non_unate`.
    NonUnate => "non_unate",
    /// `non_seq_setup_rising`: a non-sequential setup check between two
    /// pins of one cell, such as the set and reset of a flip-flop.
    NonSeqSetupRising => "non_seq_setup_rising",
    /// `non_seq_hold_rising`: a non-sequential hold check between two pins
    /// of one cell.
    NonSeqHoldRising => "non_seq_hold_rising",
    /// `clear`.
    Clear => "clear",
    /// `preset`.
    Preset => "preset",
    /// `minimum_period`.
    MinimumPeriod => "minimum_period",
    /// `min_pulse_width`.
    MinPulseWidth => "min_pulse_width",
    /// `max_clock_tree_path`.
    MaxClockTreePath => "max_clock_tree_path",
    /// `min_clock_tree_path`.
    MinClockTreePath => "min_clock_tree_path",
    /// `nochange_high_high`.
    NochangeHighHigh => "nochange_high_high",
    /// `nochange_high_low`.
    NochangeHighLow => "nochange_high_low",
    /// `nochange_low_high`.
    NochangeLowHigh => "nochange_low_high",
    /// `nochange_low_low`.
    NochangeLowLow => "nochange_low_low",
}

impl TimingType {
    pub(crate) fn is_non_sequential(self) -> bool {
        matches!(self, Self::NonSeqSetupRising | Self::NonSeqHoldRising)
    }

    pub(crate) fn is_three_state_control(self) -> bool {
        matches!(self, Self::ThreeStateEnable | Self::ThreeStateDisable)
    }
}

/// Why a parsed Liberty file could not be read into a [`Library`], and where.
#[derive(Debug, Clone, PartialEq)]
pub enum LibertyError {
    /// The file is not well-formed Liberty.
    Parse(ParseError),
    /// No `library` group among the statements of the file.
    NoLibrary {
        /// The whole file.
        span: Span,
    },
    /// A `library` group beside the first.
    DuplicateLibrary {
        /// The name of the second group.
        span: Span,
    },
    /// A group that takes one name without exactly one, or a table that
    /// names more than one template.
    GroupName {
        /// The kind of group.
        group: &'static str,
        /// The name of the group.
        span: Span,
    },
    /// A unit attribute that the library does not give.
    MissingUnit {
        /// Which unit attribute.
        unit: &'static str,
        /// The name of the `library` group.
        span: Span,
    },
    /// A unit the reader does not know.
    UnknownUnit {
        /// The unit as written: a whole string such as `1ns`, or the unit of
        /// a pair.
        text: String,
        /// The unit string, or the unit of the pair.
        span: Span,
    },
    /// Something where a number should be, or a number that is not finite or
    /// that overflows its unit.
    InvalidNumber {
        /// The text as written.
        text: String,
        /// The number.
        span: Span,
    },
    /// An attribute in a form the reader does not read: a simple attribute
    /// written as a list or the reverse, a unit pair with another count of
    /// values than two, or `related_pin` naming anything but one pin.
    AttributeForm {
        /// The name of the attribute.
        attribute: &'static str,
        /// The whole attribute.
        span: Span,
    },
    /// A keyword that is not one of the values the format defines for its
    /// attribute.
    UnknownValue {
        /// The name of the attribute.
        attribute: &'static str,
        /// The keyword as written.
        text: String,
        /// The keyword.
        span: Span,
    },
    /// A template variable that the reader does not know.
    UnknownVariable {
        /// The variable as written.
        text: String,
        /// The variable.
        span: Span,
    },
    /// An attribute that a group must have and does not.
    MissingAttribute {
        /// The kind of group that lacks it.
        group: &'static str,
        /// The name of the attribute.
        attribute: &'static str,
        /// The name of the group that lacks it, or of the template it refers to.
        span: Span,
    },
    /// An attribute given twice in one group.
    DuplicateAttribute {
        /// The name of the attribute.
        attribute: &'static str,
        /// The second occurrence.
        span: Span,
    },
    /// Two groups of one kind with one name, where the names must differ, or
    /// one of a timing arc's or of an `internal_power` group's tables twice.
    DuplicateName {
        /// The kind of group.
        group: &'static str,
        /// The shared name.
        name: String,
        /// The name of the second group.
        span: Span,
    },
    /// A table that refers to no template of the library: no
    /// `lu_table_template` for a timing table, and no `power_lut_template`
    /// nor `lu_table_template` for a power table.
    MissingTemplate {
        /// The template name as written, or the table's own name when the
        /// table gives none.
        template: String,
        /// The name of the table that refers to it.
        table: &'static str,
        /// The template name, or the name of the table.
        span: Span,
    },
    /// A power table declares or inherits an unsupported third axis.
    ThirdPowerAxis {
        /// The third variable or index declaration.
        span: Span,
    },
    /// A scalar table, of timing or of power, gives indices incompatible
    /// with a single point.
    ScalarIndex {
        /// The index declaration.
        span: Span,
    },
    /// A table with another number of values than its axes have points.
    ValueCount {
        /// The number of axis points, multiplied for a two-dimensional table.
        expected: usize,
        /// The number of values the table gives.
        found: usize,
        /// The `values` attribute.
        span: Span,
    },
    /// A table that the NLDM evaluator rejects: an axis with a single point,
    /// or one that does not run one way.
    InvalidTable {
        /// The name of the table.
        table: &'static str,
        /// What the evaluator rejected.
        source: NldmError,
        /// The name of the table group.
        span: Span,
    },
    /// An `ff` or `latch` group without two distinct, nonempty state names.
    StateVariables {
        /// The kind of group.
        group: &'static str,
        /// The invalid argument, or the group name for a wrong argument count.
        span: Span,
    },
    /// An `ff` group beside the first in one cell, where the format allows one.
    DuplicateGroup {
        /// The kind of group.
        group: &'static str,
        /// The name of the second group.
        span: Span,
    },
    /// An expression attribute that is not a boolean expression of the
    /// format's grammar.
    Expression {
        /// The name of the attribute.
        attribute: &'static str,
        /// What is wrong with the expression, and where.
        source: ParseError,
    },
    /// A name in an expression that is neither a pin of the cell, a member
    /// of one of its `bus` or `bundle` groups, nor a state variable of one
    /// of its `ff` or `latch` groups.
    UnknownName {
        /// The name as written.
        text: String,
        /// The name.
        span: Span,
    },
    /// A slew threshold of the `library` group that is not strictly between
    /// 0 and 100 % or equals the other threshold of its edge, or a
    /// `slew_derate_from_library` that is not positive.
    InvalidSlew {
        /// The name of the attribute at fault: the one whose stated value is
        /// wrong or, of a pair that does not differ, the upper one where it
        /// is stated and else the lower one.
        attribute: &'static str,
        /// The value as written.
        text: String,
        /// The value.
        span: Span,
    },
}

impl LibertyError {
    /// Where in the file the error is.
    pub fn span(&self) -> Span {
        match self {
            Self::Parse(error) => error.span,
            Self::NoLibrary { span }
            | Self::DuplicateLibrary { span }
            | Self::GroupName { span, .. }
            | Self::MissingUnit { span, .. }
            | Self::UnknownUnit { span, .. }
            | Self::InvalidNumber { span, .. }
            | Self::AttributeForm { span, .. }
            | Self::UnknownValue { span, .. }
            | Self::UnknownVariable { span, .. }
            | Self::MissingAttribute { span, .. }
            | Self::DuplicateAttribute { span, .. }
            | Self::DuplicateName { span, .. }
            | Self::MissingTemplate { span, .. }
            | Self::ThirdPowerAxis { span }
            | Self::ScalarIndex { span }
            | Self::ValueCount { span, .. }
            | Self::InvalidTable { span, .. }
            | Self::StateVariables { span, .. }
            | Self::DuplicateGroup { span, .. }
            | Self::UnknownName { span, .. }
            | Self::InvalidSlew { span, .. } => *span,
            Self::Expression { source, .. } => source.span,
        }
    }
}

impl fmt::Display for LibertyError {
    /// `line:column: message`, in the manner of a compiler diagnostic.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: ", self.span().start)?;
        match self {
            Self::Parse(error) => f.write_str(&error.message),
            Self::NoLibrary { .. } => f.write_str("no library group in the file"),
            Self::DuplicateLibrary { .. } => f.write_str("more than one library group"),
            Self::GroupName { group, .. } => {
                write!(f, "{group} group needs exactly one name")
            }
            Self::MissingUnit { unit, .. } => write!(f, "no {unit} in the library"),
            Self::UnknownUnit { text, .. } => write!(f, "unknown unit {text:?}"),
            Self::InvalidNumber { text, .. } => write!(f, "{text:?} is not a finite number"),
            Self::AttributeForm { attribute, .. } => {
                write!(
                    f,
                    "attribute {attribute:?} is not in a form this reader reads"
                )
            }
            Self::UnknownValue {
                attribute, text, ..
            } => {
                write!(f, "{text:?} is not a {attribute}")
            }
            Self::UnknownVariable { text, .. } => {
                write!(f, "unknown template variable {text:?}")
            }
            Self::MissingAttribute {
                group, attribute, ..
            } => {
                write!(f, "{group} group without {attribute}")
            }
            Self::DuplicateAttribute { attribute, .. } => {
                write!(f, "{attribute} is given twice")
            }
            Self::DuplicateName { group, name, .. } => {
                write!(f, "two {group} groups named {name:?}")
            }
            Self::MissingTemplate {
                template, table, ..
            } => {
                // A power table may name a template of either group.
                let groups = if TableKind::from_name(table).is_some_and(TableKind::is_power) {
                    "power_lut_template or lu_table_template"
                } else {
                    TIMING_TEMPLATE
                };
                write!(f, "no {groups} named {template:?}, referenced by {table}")
            }
            Self::ThirdPowerAxis { .. } => f.write_str("power tables support at most two axes"),
            Self::ScalarIndex { .. } => {
                f.write_str("a scalar table allows only an optional index_1 with one point")
            }
            Self::ValueCount {
                expected, found, ..
            } => write!(f, "{expected} values needed for the axes, found {found}"),
            Self::InvalidTable { table, source, .. } => write!(f, "{table}: {source}"),
            Self::StateVariables { group, .. } => {
                write!(
                    f,
                    "{group} group needs exactly two distinct, nonempty state variable names"
                )
            }
            Self::DuplicateGroup { group, .. } => {
                write!(f, "{group} group is given twice in one cell")
            }
            Self::Expression { attribute, source } => {
                write!(
                    f,
                    "{attribute:?} is not a boolean expression: {}",
                    source.message
                )
            }
            Self::UnknownName { text, .. } => {
                write!(f, "{text:?} names no pin or state variable of the cell")
            }
            Self::InvalidSlew {
                attribute, text, ..
            } => write!(
                f,
                "{attribute} is {text}: a slew threshold lies strictly between 0 and 100 % and \
                 differs from the other threshold of its edge, and a slew derate is positive"
            ),
        }
    }
}

impl From<ParseError> for LibertyError {
    fn from(error: ParseError) -> Self {
        Self::Parse(error)
    }
}

impl std::error::Error for LibertyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Parse(error) => Some(error),
            Self::InvalidTable { source, .. } => Some(source),
            Self::Expression { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// The one name of a group that takes one, as `library ( name )` does.
fn group_name<'a>(group: &Group<'a>, kind: &'static str) -> Result<&'a str, LibertyError> {
    match group.args.as_slice() {
        [name] => Ok(name.unquoted()),
        _ => Err(LibertyError::GroupName {
            group: kind,
            span: group.name_span,
        }),
    }
}

/// An attribute of a group: simple, `name : value ;`, or complex,
/// `name ( values ) ;`.
enum Attribute<'a> {
    Simple(&'a Attr<'a>),
    Complex(&'a ComplexAttr<'a>),
}

impl Attribute<'_> {
    fn span(&self) -> Span {
        match self {
            Self::Simple(attr) => attr.span,
            Self::Complex(attr) => attr.span,
        }
    }
}

/// The one attribute called `name` among `items`, simple or complex. A group
/// of that name is not an attribute, and two attributes are an error.
fn attribute<'a>(
    items: &'a [Item<'a>],
    name: &'static str,
) -> Result<Option<Attribute<'a>>, LibertyError> {
    let mut found = None;
    for item in items {
        let here = match item {
            Item::Attr(attr) if attr.name == name => Some(Attribute::Simple(attr)),
            Item::ComplexAttr(attr) if attr.name == name => Some(Attribute::Complex(attr)),
            _ => None,
        };
        if here.is_some() {
            if found.is_some() {
                return Err(LibertyError::DuplicateAttribute {
                    attribute: name,
                    span: item.span(),
                });
            }
            found = here;
        }
    }
    Ok(found)
}

/// The simple attribute called `name`, or the error for one written as a list.
fn simple<'a>(
    items: &'a [Item<'a>],
    name: &'static str,
) -> Result<Option<&'a Attr<'a>>, LibertyError> {
    match attribute(items, name)? {
        None => Ok(None),
        Some(Attribute::Simple(attr)) => Ok(Some(attr)),
        Some(other) => Err(LibertyError::AttributeForm {
            attribute: name,
            span: other.span(),
        }),
    }
}

/// The complex attribute called `name`, or the error for one written as a
/// simple attribute.
fn complex<'a>(
    items: &'a [Item<'a>],
    name: &'static str,
) -> Result<Option<&'a ComplexAttr<'a>>, LibertyError> {
    match attribute(items, name)? {
        None => Ok(None),
        Some(Attribute::Complex(attr)) => Ok(Some(attr)),
        Some(other) => Err(LibertyError::AttributeForm {
            attribute: name,
            span: other.span(),
        }),
    }
}

/// The simple attribute called `name` read by `from_name`, or the error for a
/// value it does not know.
fn keyword<T>(
    items: &[Item<'_>],
    name: &'static str,
    from_name: fn(&str) -> Option<T>,
) -> Result<Option<T>, LibertyError> {
    match simple(items, name)? {
        None => Ok(None),
        Some(attr) => {
            from_name(attr.value.unquoted())
                .map(Some)
                .ok_or_else(|| LibertyError::UnknownValue {
                    attribute: name,
                    text: attr.value.unquoted().to_owned(),
                    span: attr.value.span,
                })
        }
    }
}

/// The template variable that `value` names.
fn variable(value: &Value<'_>) -> Result<Variable, LibertyError> {
    Variable::from_name(value.unquoted()).ok_or_else(|| LibertyError::UnknownVariable {
        text: value.unquoted().to_owned(),
        span: value.span,
    })
}

/// `value` as a number in canonical units.
fn number(scale: Scale, value: &Value<'_>) -> Result<f64, LibertyError> {
    scale
        .apply(value.unquoted())
        .ok_or_else(|| LibertyError::InvalidNumber {
            text: value.unquoted().to_owned(),
            span: value.span,
        })
}

/// The numbers in the values of a list attribute such as
/// `index_1 ( "0.010, 0.100" )`, in canonical units. Within a value, comma
/// and white space separate the numbers, and so does a `\` that ends its
/// line inside a string.
fn numbers(scale: Scale, attr: &ComplexAttr<'_>) -> Result<Vec<f64>, LibertyError> {
    let mut numbers = Vec::new();
    for value in &attr.values {
        for (range, token) in tokens(value.unquoted()) {
            match scale.apply(token) {
                Some(number) => numbers.push(number),
                None => {
                    return Err(LibertyError::InvalidNumber {
                        text: token.to_owned(),
                        span: within(value, range),
                    })
                }
            }
        }
    }
    Ok(numbers)
}

/// Splits the text of one value of a list attribute into its numbers, each
/// with the range of the text it occupies.
fn tokens(text: &str) -> Vec<(Range<usize>, &str)> {
    let mut tokens = Vec::new();
    let mut start = None;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let separator = if c == ',' || c.is_whitespace() {
            true
        } else if c == '\\' && matches!(chars.peek(), Some((_, '\n' | '\r'))) {
            if let Some((_, line_break)) = chars.next() {
                if line_break == '\r' && matches!(chars.peek(), Some((_, '\n'))) {
                    chars.next();
                }
            }
            true
        } else {
            false
        };
        if separator {
            if let Some(from) = start.take() {
                tokens.push((from..at, &text[from..at]));
            }
        } else if start.is_none() {
            start = Some(at);
        }
    }
    if let Some(from) = start {
        tokens.push((from..text.len(), &text[from..]));
    }
    tokens
}

/// The span of the `range` of a value's unquoted text, for a number inside a
/// list.
fn within(value: &Value<'_>, range: Range<usize>) -> Span {
    let quote = usize::from(value.kind == ValueKind::String);
    let start = value.span.start;
    let position = |end: usize| {
        value
            .text
            .get(..quote + end)
            .map_or(start, |before| start.after(before))
    };
    Span::new(position(range.start), position(range.end))
}

/// Whether `axis` runs from high to low.
fn runs_down(axis: &[f64]) -> bool {
    matches!((axis.first(), axis.last()), (Some(first), Some(last)) if first > last)
}

/// Reorders the row-major `values`, `width` to a row, so that the last row
/// comes first.
fn reverse_rows(values: &mut Vec<f64>, width: usize) {
    if width == 0 {
        return;
    }
    let mut reordered = Vec::with_capacity(values.len());
    for row in values.rchunks(width) {
        reordered.extend_from_slice(row);
    }
    *values = reordered;
}

/// Where a table is in the file, for the errors it can give.
struct TableAt {
    /// Which table it is.
    kind: TableKind,
    /// The name of the table group.
    name: Span,
    /// Its `values` attribute.
    values: Span,
}

impl TableAt {
    /// Checks that a table has one value per point of its axes.
    fn count(&self, expected: usize, values: &[f64]) -> Result<(), LibertyError> {
        if values.len() == expected {
            Ok(())
        } else {
            Err(LibertyError::ValueCount {
                expected,
                found: values.len(),
                span: self.values,
            })
        }
    }

    /// The error for a table that the NLDM evaluator rejected.
    fn invalid(&self, source: NldmError) -> LibertyError {
        LibertyError::InvalidTable {
            table: self.kind.name(),
            source,
            span: self.name,
        }
    }
}
