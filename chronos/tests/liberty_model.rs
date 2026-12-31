//! The typed Liberty model, `chronos::liberty::Library`, against the Liberty
//! fixtures in `tests/fixtures/liberty` and against sources written here for
//! their errors.
//!
//! Every expected number is a decimal literal in the canonical unit,
//! picoseconds or femtofarads, compared for equality: the reader scales a
//! number by moving its decimal point, so nothing is lost on the way. Every
//! expected span is located by `span_of`, which counts lines and characters
//! from the start of the source on its own. A pin function and the
//! expressions of an `ff` or `latch` group are checked against `Expr::parse`
//! and against truth tables evaluated by hand, as are the bus and bundle
//! members a function names.

mod common;

use std::error::Error;
use std::fs;
use std::ops::Range;
use std::path::Path;

use chronos::liberty::{
    parse, ClearPreset, Direction, Expr, InternalPower, LibertyError, Library, ParseError, Pin,
    Pos, PowerTable, Quantity, SlewThresholds, Span, Table, TimingArc, TimingSense, TimingType,
    Variable, MAX_NESTING,
};
use chronos::nldm::NldmError;
use common::{offset_of, pos_at, span_of};

type R<T> = Result<T, Box<dyn Error>>;

const SYNTHETIC: &str = "synthetic_multi_cell_nldm.lib";
const IHP_EXCERPT: &str = "ihp_sg13g2_buf_1_excerpt.lib";
const ALTERNATE: &str = "synthetic_alternate_units.lib";
const BUS_BUNDLE: &str = "synthetic_bus_bundle.lib";

const UNITS: &str = "  time_unit : \"1ns\";\n  capacitive_load_unit (1, pf);\n  voltage_unit : \"1V\";\n  current_unit : \"1mA\";\n  pulling_resistance_unit (1, kohm);\n  leakage_power_unit : \"nW\";\n";

const TEMPLATE: &str = "  lu_table_template (t) {\n    variable_1 : input_net_transition;\n    index_1 (\"0.010, 0.100\");\n  }\n";

const GRID: &str = "  lu_table_template (t) {\n    variable_1 : input_net_transition;\n    variable_2 : total_output_net_capacitance;\n    index_1 (\"0.010, 0.100\");\n    index_2 (\"0.010, 0.200\");\n  }\n";

const VALUES: &str = "          values ( \"0.0213, 0.0388\", \"0.0255, 0.0431\" );\n";

fn fixture(name: &str) -> R<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/liberty")
        .join(name);
    Ok(fs::read_to_string(&path)?)
}

fn load(src: &str) -> Result<Library, LibertyError> {
    Library::from_ast(&parse(src)?)
}

/// A library called `demo` with `units`, `TEMPLATE` and `body`.
fn library_with(units: &str, body: &str) -> String {
    format!("library (demo) {{\n{units}{TEMPLATE}{body}}}\n")
}

/// A library with `UNITS`, `TEMPLATE` and `body`.
fn library(body: &str) -> String {
    library_with(UNITS, body)
}

/// A library whose one cell holds `body`.
fn cell(body: &str) -> String {
    library(&format!("  cell (c) {{\n{body}  }}\n"))
}

/// A cell whose one pin `A` holds `body`.
fn pin(body: &str) -> String {
    cell(&format!("    pin (A) {{\n{body}    }}\n"))
}

/// An output pin with one timing group whose body is `body`.
fn timing(body: &str) -> String {
    pin(&format!(
        "      direction : output;\n      timing () {{\n        related_pin : \"A\";\n{body}      }}\n"
    ))
}

/// A timing group with one `cell_rise` group whose body is `table`.
fn rise_table(table: &str) -> String {
    timing(&format!("        cell_rise (t) {{\n{table}        }}\n"))
}

/// A template body that differs from `TEMPLATE` in its `items`.
fn template(items: &str) -> String {
    format!("  lu_table_template (t) {{\n{items}  }}\n")
}

/// The span of the whole of `src`.
fn whole(src: &str) -> Span {
    Span::new(Pos::START, pos_at(src, src.len()))
}

/// The axis and values of a one-dimensional table.
fn one(table: &Table) -> (&[f64], &[f64]) {
    match table {
        Table::One { table, .. } => (table.axis(), table.values()),
        Table::Two { .. } | Table::Scalar(_) => panic!("expected a one-dimensional table"),
    }
}

/// Both axes and the values of a two-dimensional table.
fn two(table: &Table) -> (&[f64], &[f64], &[f64]) {
    match table {
        Table::Two { table, .. } => (table.axis1(), table.axis2(), table.values()),
        Table::One { .. } | Table::Scalar(_) => panic!("expected a two-dimensional table"),
    }
}

/// The `n`th timing arc of `pin`, which has exactly `n + 1` arcs.
fn arc(pin: &Pin, n: usize) -> R<&TimingArc> {
    assert_eq!(pin.timing.len(), n + 1, "timing arcs of pin {}", pin.name);
    Ok(&pin.timing[n])
}

/// The table in `slot`, named `name`, which the pin must have.
fn table<'a>(slot: &'a Option<Table>, name: &str) -> R<&'a Table> {
    slot.as_ref()
        .ok_or_else(|| format!("no {name} table").into())
}

/// A cell of `library`, which it must have.
fn cell_of<'a>(library: &'a Library, name: &str) -> R<&'a chronos::liberty::Cell> {
    library
        .cell(name)
        .ok_or_else(|| format!("no cell {name:?}").into())
}

/// A pin of `cell`, which it must have.
fn pin_of<'a>(cell: &'a chronos::liberty::Cell, name: &str) -> R<&'a Pin> {
    cell.pin(name)
        .ok_or_else(|| format!("no pin {name:?}").into())
}

#[test]
fn library_drive_limits_default_only_on_outputs() -> R<()> {
    let lib = load(&library(
        r#"
        default_max_transition : 0.020;
        default_max_capacitance : 0.030;
        default_max_fanout : 4;
        cell (c) {
            pin (A) { direction : input; }
            pin (B) { direction : inout; }
            pin (C) { direction : internal; }
            pin (Y) { direction : output; }
            pin (Z) { direction : output; max_transition : 0.011; max_capacitance : 0.012; max_fanout : 2; }
        }"#,
    ))?;
    let cell = cell_of(&lib, "c")?;
    let limits = |pin: &Pin| {
        (
            lib.max_transition(pin),
            lib.max_capacitance(pin),
            lib.max_fanout(pin),
        )
    };
    for name in ["A", "B", "C"] {
        assert_eq!(limits(pin_of(cell, name)?), (None, None, None));
    }
    assert_eq!(
        limits(pin_of(cell, "Y")?),
        (Some(20.0), Some(30.0), Some(4.0))
    );
    assert_eq!(
        limits(pin_of(cell, "Z")?),
        (Some(11.0), Some(12.0), Some(2.0))
    );
    Ok(())
}

#[test]
fn synthetic_fixture_loads_with_units_templates_cells_pins_and_arcs() -> R<()> {
    let library = load(&fixture(SYNTHETIC)?)?;
    assert_eq!(library.name, "chronos_synthetic_nldm");

    assert_eq!(library.units.time.factor(), 1000.0);
    assert_eq!(library.units.capacitance.factor(), 1000.0);
    assert_eq!(library.units.voltage.factor(), 1.0);
    assert_eq!(library.units.current.factor(), 0.001);
    assert_eq!(library.units.resistance.factor(), 1000.0);
    assert_eq!(library.units.power.factor(), 1e-9);
    assert_eq!(
        library
            .units
            .scale(Variable::TotalOutputNetCapacitance.quantity()),
        library.units.capacitance
    );
    assert_eq!(
        library.units.scale(Variable::InputNetTransition.quantity()),
        library.units.time
    );

    let names: Vec<_> = library.templates.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["delay_2x2", "constraint_2x1"]);
    let delay = library.template("delay_2x2").ok_or("no delay_2x2")?;
    assert_eq!(delay.variable_1, Variable::InputNetTransition);
    assert_eq!(delay.variable_2, Some(Variable::TotalOutputNetCapacitance));
    assert_eq!(delay.index_1, [10.0, 100.0]);
    assert_eq!(delay.index_2.as_deref(), Some([10.0, 200.0].as_slice()));
    let constraint = library
        .template("constraint_2x1")
        .ok_or("no constraint_2x1")?;
    assert_eq!(constraint.variable_1, Variable::ConstrainedPinTransition);
    assert_eq!(constraint.variable_2, None);
    assert_eq!(constraint.index_1, [10.0, 100.0]);
    assert!(constraint.index_2.is_none());
    assert!(library.template("delay_3x3").is_none());

    let names: Vec<_> = library.cells.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["inv_1", "nand2_1", "dfr_1"]);
    assert!(library.cell("inv_2").is_none());

    let inv = cell_of(&library, "inv_1")?;
    let names: Vec<_> = inv.pins.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["A", "Y"]);
    let a = pin_of(inv, "A")?;
    assert_eq!(a.direction, Direction::Input);
    assert_eq!(a.capacitance, Some(2.4));
    assert_eq!(a.rise_capacitance, None);
    assert_eq!(a.fall_capacitance, None);
    assert_eq!(a.max_transition, Some(1500.0));
    assert_eq!(a.max_capacitance, None);
    assert!(a.timing.is_empty());
    assert!(inv.pin("B").is_none());

    let y = pin_of(inv, "Y")?;
    assert_eq!(y.direction, Direction::Output);
    assert_eq!(y.capacitance, None);
    assert_eq!(y.max_capacitance, Some(350.0));
    assert_eq!(y.max_transition, None);
    let y_arc = arc(y, 0)?;
    assert_eq!(y_arc.related_pin.as_deref(), Some("A"));
    assert_eq!(y_arc.timing_sense, Some(TimingSense::NegativeUnate));
    assert_eq!(y_arc.timing_type, Some(TimingType::Combinational));
    let rise = table(&y_arc.cell_rise, "cell_rise")?;
    assert_eq!(rise.variable_1(), Some(Variable::InputNetTransition));
    assert_eq!(rise.variable_2(), Some(Variable::TotalOutputNetCapacitance));
    assert_eq!(
        two(rise),
        (
            [10.0, 100.0].as_slice(),
            [10.0, 200.0].as_slice(),
            [21.3, 38.8, 25.5, 43.1].as_slice()
        )
    );
    assert_eq!(rise.eval(100.0, 10.0), 25.5);
    assert_eq!(
        two(table(&y_arc.cell_fall, "cell_fall")?).2,
        [19.8, 35.1, 23.6, 39.4]
    );
    assert!(y_arc.rise_transition.is_none());
    assert!(y_arc.fall_transition.is_none());
    assert!(y_arc.rise_constraint.is_none());
    assert!(y_arc.fall_constraint.is_none());

    let nand = cell_of(&library, "nand2_1")?;
    assert_eq!(pin_of(nand, "A")?.capacitance, Some(2.7));
    assert_eq!(pin_of(nand, "B")?.capacitance, Some(2.7));
    let y = pin_of(nand, "Y")?;
    // The first arc, whose table has the comments inside it, comes from A.
    let first = &y.timing[0];
    assert_eq!(first.related_pin.as_deref(), Some("A"));
    assert_eq!(
        two(table(&first.cell_rise, "cell_rise")?).2,
        [24.6, 42.1, 29.1, 46.8]
    );
    let second = arc(y, 1)?;
    assert_eq!(second.related_pin.as_deref(), Some("B"));
    assert_eq!(
        two(table(&second.cell_rise, "cell_rise")?).2,
        [25.1, 42.6, 29.7, 47.4]
    );

    let dfr = cell_of(&library, "dfr_1")?;
    assert_eq!(pin_of(dfr, "CLK")?.capacitance, Some(3.1));
    assert!(dfr.pin("IQ").is_none());
    let q = pin_of(dfr, "Q")?;
    assert_eq!(q.direction, Direction::Output);
    assert_eq!(q.max_capacitance, Some(350.0));
    assert!(q.timing.is_empty());
    let setup = arc(pin_of(dfr, "D")?, 0)?;
    assert_eq!(setup.related_pin.as_deref(), Some("CLK"));
    assert_eq!(setup.timing_sense, None);
    assert_eq!(setup.timing_type, Some(TimingType::SetupRising));
    let constraint = table(&setup.rise_constraint, "rise_constraint")?;
    assert_eq!(
        constraint.variable_1(),
        Some(Variable::ConstrainedPinTransition)
    );
    assert_eq!(constraint.variable_2(), None);
    assert_eq!(
        one(constraint),
        ([10.0, 100.0].as_slice(), [71.0, 98.0].as_slice())
    );
    // 40 ps of the 90 ps from the first axis point to the second.
    assert_eq!(constraint.eval(50.0, 7.0), 83.0);
    assert_eq!(
        one(table(&setup.fall_constraint, "fall_constraint")?).1,
        [64.0, 89.0]
    );
    assert!(setup.cell_rise.is_none());
    assert!(setup.cell_fall.is_none());
    Ok(())
}

#[test]
fn ihp_excerpt_loads_into_the_model() -> R<()> {
    let library = load(&fixture(IHP_EXCERPT)?)?;
    assert_eq!(library.name, "sg13g2_stdcell_typ_1p50V_25C");

    assert_eq!(library.units.time.factor(), 1000.0);
    assert_eq!(library.units.capacitance.factor(), 1000.0);
    assert_eq!(library.units.voltage.factor(), 1.0);
    assert_eq!(library.units.current.factor(), 1e-6);
    assert_eq!(library.units.resistance.factor(), 1000.0);
    assert_eq!(library.units.power.factor(), 1e-12);

    let names: Vec<_> = library.templates.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["CONSTRAINT_4x4", "TIMING_DELAY_7x7ds1"]);
    let delay = library
        .template("TIMING_DELAY_7x7ds1")
        .ok_or("no TIMING_DELAY_7x7ds1")?;
    assert_eq!(delay.variable_1, Variable::InputNetTransition);
    assert_eq!(delay.variable_2, Some(Variable::TotalOutputNetCapacitance));
    assert_eq!(
        delay.index_1.as_slice(),
        [18.6, 96.6, 174.0, 329.4, 640.8, 1263.0, 2507.4].as_slice()
    );
    assert_eq!(
        delay.index_2.as_deref(),
        Some([1.0, 23.4, 39.0, 64.8, 108.0, 180.0, 300.0].as_slice())
    );

    assert_eq!(library.cells.len(), 1);
    let cell = cell_of(&library, "sg13g2_buf_1")?;
    let names: Vec<_> = cell.pins.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["X", "A"]);

    let a = pin_of(cell, "A")?;
    assert_eq!(a.direction, Direction::Input);
    assert_eq!(a.capacitance, Some(2.39619));
    assert_eq!(a.rise_capacitance, Some(2.43644));
    assert_eq!(a.fall_capacitance, Some(2.35595));
    assert_eq!(a.max_transition, Some(2507.4));
    assert_eq!(a.max_capacitance, None);
    assert!(a.timing.is_empty());

    let x = pin_of(cell, "X")?;
    assert_eq!(x.direction, Direction::Output);
    assert_eq!(x.capacitance, None);
    assert_eq!(x.max_capacitance, Some(300.0));
    let x_arc = arc(x, 0)?;
    assert_eq!(x_arc.related_pin.as_deref(), Some("A"));
    assert_eq!(x_arc.timing_sense, Some(TimingSense::PositiveUnate));
    assert_eq!(x_arc.timing_type, Some(TimingType::Combinational));

    let slews = [18.6, 96.6, 174.0, 329.4, 640.8, 1263.0, 2507.4];
    let loads = [1.0, 23.4, 39.0, 64.8, 108.0, 180.0, 300.0];
    for (slot, name) in [
        (&x_arc.cell_rise, "cell_rise"),
        (&x_arc.rise_transition, "rise_transition"),
        (&x_arc.cell_fall, "cell_fall"),
        (&x_arc.fall_transition, "fall_transition"),
    ] {
        let table = table(slot, name)?;
        assert_eq!(
            table.variable_1(),
            Some(Variable::InputNetTransition),
            "{name}"
        );
        assert_eq!(
            table.variable_2(),
            Some(Variable::TotalOutputNetCapacitance),
            "{name}"
        );
        assert_eq!(
            two(table),
            (slews.as_slice(), loads.as_slice(), two(table).2),
            "{name}"
        );
        assert_eq!(two(table).2.len(), 49, "{name}");
    }
    let (rise, fall, rise_slew, fall_slew) = (
        two(table(&x_arc.cell_rise, "cell_rise")?).2,
        two(table(&x_arc.cell_fall, "cell_fall")?).2,
        two(table(&x_arc.rise_transition, "rise_transition")?).2,
        two(table(&x_arc.fall_transition, "fall_transition")?).2,
    );
    assert_eq!(
        &rise[..7],
        [35.6861, 82.4825, 113.566, 164.778, 250.479, 393.078, 630.851]
    );
    assert_eq!(
        &rise[42..],
        [161.935, 238.752, 274.561, 328.983, 418.081, 564.043, 805.197]
    );
    assert_eq!(rise[3 * 7 + 4], 301.676);
    assert_eq!(
        &fall[..7],
        [37.3108, 77.3128, 102.47, 143.875, 212.999, 328.198, 520.031]
    );
    assert_eq!(fall[48], 711.177);
    assert_eq!(&rise_slew[..3], [11.0685, 75.6936, 121.693]);
    assert_eq!(rise_slew[6 * 7 + 6], 905.209);
    assert_eq!(fall_slew[25], 241.293);
    assert!(x_arc.rise_constraint.is_none());
    assert!(x_arc.fall_constraint.is_none());
    Ok(())
}

#[test]
fn alternate_units_scale_exactly_to_picoseconds_and_femtofarads() -> R<()> {
    let library = load(&fixture(ALTERNATE)?)?;
    assert_eq!(library.name, "chronos_synthetic_units");

    assert_eq!(library.units.time.factor(), 10.0);
    assert_eq!(library.units.capacitance.factor(), 100.0);
    assert_eq!(library.units.voltage.factor(), 0.001);
    assert_eq!(library.units.current.factor(), 1e-6);
    assert_eq!(library.units.resistance.factor(), 10.0);
    assert_eq!(library.units.power.factor(), 1e-3);

    let names: Vec<_> = library.cells.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["buf_2", "dff_1"]);
    let buf = cell_of(&library, "buf_2")?;
    let a = pin_of(buf, "A")?;
    assert_eq!(a.direction, Direction::Input);
    assert_eq!(a.capacitance, Some(2.5));
    assert_eq!(a.rise_capacitance, Some(2.6));
    assert_eq!(a.fall_capacitance, Some(2.4));
    assert_eq!(a.max_transition, Some(15.0));
    assert_eq!(a.max_capacitance, None);
    let y = pin_of(buf, "Y")?;
    assert_eq!(y.max_capacitance, Some(50.0));
    assert_eq!(y.max_transition, Some(20.0));

    let dff = cell_of(&library, "dff_1")?;
    assert_eq!(pin_of(dff, "CLK")?.capacitance, Some(3.0));
    assert_eq!(pin_of(dff, "D")?.capacitance, Some(2.5));
    assert_eq!(pin_of(dff, "Q")?.max_capacitance, Some(40.0));
    Ok(())
}

#[test]
fn a_table_borrows_its_template_axes_or_overrides_them() -> R<()> {
    let library = load(&fixture(ALTERNATE)?)?;
    let y = pin_of(cell_of(&library, "buf_2")?, "Y")?;
    let timing = arc(y, 0)?;
    assert_eq!(timing.timing_sense, Some(TimingSense::PositiveUnate));
    assert_eq!(timing.timing_type, Some(TimingType::CombinationalRise));
    assert_eq!(timing.related_pin.as_deref(), Some("A"));

    let rise = table(&timing.cell_rise, "cell_rise")?;
    assert_eq!(rise.variable_1(), Some(Variable::InputNetTransition));
    assert_eq!(rise.variable_2(), None);
    assert_eq!(rise.axis2(), None);
    assert_eq!(
        one(rise),
        (
            [50.0, 100.0, 500.0].as_slice(),
            [10.0, 20.0, 44.0].as_slice()
        )
    );

    let fall = table(&timing.cell_fall, "cell_fall")?;
    assert_eq!(fall.variable_1(), Some(Variable::InputNetTransition));
    assert_eq!(fall.variable_2(), Some(Variable::TotalOutputNetCapacitance));
    assert_eq!(
        two(fall),
        (
            [100.0, 200.0].as_slice(),
            [50.0, 100.0].as_slice(),
            [11.0, 22.0, 33.0, 44.0].as_slice()
        )
    );

    let template = library
        .template("slew_load_2x2_desc")
        .ok_or("no slew_load_2x2_desc")?;
    assert_eq!(template.variable_1, Variable::InputNetTransition);
    assert_eq!(
        template.variable_2,
        Some(Variable::TotalOutputNetCapacitance)
    );
    assert_eq!(template.index_1, [40.0, 10.0]);
    assert_eq!(template.index_2.as_deref(), Some([20.0, 10.0].as_slice()));
    assert!(timing.fall_transition.is_none());
    assert!(timing.rise_constraint.is_none());

    let d = pin_of(cell_of(&library, "dff_1")?, "D")?;
    assert_eq!(d.timing.len(), 2);
    let setup = &d.timing[0];
    assert_eq!(setup.timing_type, Some(TimingType::SetupRising));
    assert_eq!(setup.timing_sense, None);
    let constraint = table(&setup.rise_constraint, "rise_constraint")?;
    assert_eq!(
        constraint.variable_1(),
        Some(Variable::ConstrainedPinTransition)
    );
    assert_eq!(
        constraint.variable_2(),
        Some(Variable::RelatedPinTransition)
    );
    assert_eq!(
        two(constraint),
        (
            [5.0, 15.0, 25.0].as_slice(),
            [10.0, 20.0].as_slice(),
            [1.1, 1.2, 1.3, 2.1, 2.2, 2.3].as_slice()
        )
    );
    let hold = &d.timing[1];
    assert_eq!(hold.timing_type, Some(TimingType::HoldRising));
    assert_eq!(hold.timing_sense, None);
    assert_eq!(
        two(table(&hold.fall_constraint, "fall_constraint")?),
        (
            [5.0, 10.0].as_slice(),
            [10.0, 20.0].as_slice(),
            [3.1, 3.2, 4.1, 4.2].as_slice()
        )
    );

    let q = pin_of(cell_of(&library, "dff_1")?, "Q")?;
    let clk_to_q = arc(q, 0)?;
    assert_eq!(clk_to_q.timing_sense, Some(TimingSense::NonUnate));
    assert_eq!(clk_to_q.timing_type, Some(TimingType::RisingEdge));
    assert_eq!(
        one(table(&clk_to_q.cell_rise, "cell_rise")?),
        (
            [100.0, 200.0, 300.0, 400.0].as_slice(),
            [21.0, 22.0, 23.0, 24.0].as_slice()
        )
    );
    Ok(())
}

#[test]
fn a_descending_axis_is_reversed_together_with_its_values() -> R<()> {
    let library = load(&fixture(ALTERNATE)?)?;
    let y = pin_of(cell_of(&library, "buf_2")?, "Y")?;
    let slew = table(&y.timing[0].rise_transition, "rise_transition")?;
    assert_eq!(
        two(slew),
        (
            [10.0, 40.0].as_slice(),
            [10.0, 20.0].as_slice(),
            [45.0, 35.0, 25.0, 15.0].as_slice()
        )
    );
    assert_eq!(slew.eval(10.0, 10.0), 45.0);
    assert_eq!(slew.eval(10.0, 20.0), 35.0);
    assert_eq!(slew.eval(40.0, 10.0), 25.0);
    assert_eq!(slew.eval(40.0, 20.0), 15.0);
    Ok(())
}

#[test]
fn a_one_dimensional_axis_is_reversed_together_with_its_values() -> R<()> {
    // The template's axis runs down; the table borrows it.
    let src = rise_table("          values ( \"0.0213, 0.0388\" );\n")
        .replace("index_1 (\"0.010, 0.100\");", "index_1 (\"0.100, 0.010\");");
    assert_eq!(
        read_rise(&load(&src)?)?,
        (vec![10.0, 100.0], vec![38.8, 21.3])
    );
    let library = load(&src)?;
    let table = table(
        &cell_of(&library, "c")?.pin("A").ok_or("no pin A")?.timing[0].cell_rise,
        "cell_rise",
    )?;
    assert_eq!(table.eval(10.0, 0.0), 38.8);
    assert_eq!(table.eval(100.0, 0.0), 21.3);
    // Halfway in time between the two points, as the axis now runs up.
    assert!((table.eval(55.0, 0.0) - 30.05).abs() < 1e-12);

    // The table's own axis runs down too, and overrides the template's.
    let src = rise_table(
        "          index_1 ( \"0.100, 0.050\" );\n          values ( \"0.0431, 0.0255\" );\n",
    );
    assert_eq!(
        read_rise(&load(&src)?)?,
        (vec![50.0, 100.0], vec![25.5, 43.1])
    );
    Ok(())
}

#[test]
fn off_grid_cell_rise_matches_a_hand_computed_bilinear_value() -> R<()> {
    let library = load(&fixture(SYNTHETIC)?)?;
    let y = pin_of(cell_of(&library, "inv_1")?, "Y")?;
    let rise = table(&y.timing[0].cell_rise, "cell_rise")?;

    // The fixture's table, read by eye: slews of 10 and 100 ps, loads of 10
    // and 200 fF, in picoseconds.
    let (slew, load) = (50.0, 100.0);
    let along_slew = (slew - 10.0) / (100.0 - 10.0);
    let along_load = (load - 10.0) / (200.0 - 10.0);
    let at_low_load = 21.3 + along_slew * (25.5 - 21.3);
    let at_high_load = 38.8 + along_slew * (43.1 - 38.8);
    let expected: f64 = at_low_load + along_load * (at_high_load - at_low_load);

    let got = rise.eval(slew, load);
    let rel_err = (got - expected).abs() / expected.abs();
    assert!(
        rel_err < 1e-9,
        "got {got}, want {expected} (rel err {rel_err:e})"
    );

    for (slew, load, expected) in [
        (10.0, 10.0, 21.3),
        (100.0, 200.0, 43.1),
        (100.0, 10.0, 25.5),
        (10.0, 200.0, 38.8),
    ] {
        assert_eq!(rise.eval(slew, load), expected, "slew {slew}, load {load}");
    }
    Ok(())
}

#[test]
fn the_model_records_what_the_file_says_and_no_default() -> R<()> {
    // No capacitance is read from rise_capacitance, and nothing comes of the
    // attributes the model does not read.
    let library = load(&pin(
        "      direction : input;\n      rise_capacitance : 0.002;\n      min_capacitance : 0.001;\n      fanout_load : 1.0;\n      function : \"A\";\n",
    ))?;
    let a = pin_of(cell_of(&library, "c")?, "A")?;
    assert_eq!(
        (a.capacitance, a.rise_capacitance, a.fall_capacitance),
        (None, Some(2.0), None)
    );
    assert_eq!((a.max_transition, a.max_capacitance), (None, None));
    assert!(a.timing.is_empty());

    // A timing group with nothing in it is an arc with nothing in it, and
    // timing_sense and timing_type stay absent.
    let library = load(&timing("        timing_type : three_state_disable;\n"))?;
    let a = pin_of(cell_of(&library, "c")?, "A")?;
    assert_eq!(a.timing.len(), 1);
    assert_eq!(a.timing[0].related_pin.as_deref(), Some("A"));
    assert_eq!(a.timing[0].timing_sense, None);
    assert_eq!(a.timing[0].timing_type, Some(TimingType::ThreeStateDisable));
    assert!([
        &a.timing[0].cell_rise,
        &a.timing[0].cell_fall,
        &a.timing[0].rise_transition,
        &a.timing[0].fall_transition,
        &a.timing[0].rise_constraint,
        &a.timing[0].fall_constraint,
    ]
    .iter()
    .all(|slot| slot.is_none()));
    let library = load(&timing("").replace("        related_pin : \"A\";\n", ""))?;
    let a = pin_of(cell_of(&library, "c")?, "A")?;
    assert_eq!(a.timing[0].related_pin, None);
    Ok(())
}

#[test]
fn a_library_without_cells_still_reads_its_units() -> R<()> {
    let library = load(&format!("library (empty) {{\n{UNITS}}}\n"))?;
    assert_eq!(library.name, "empty");
    assert!(library.templates.is_empty());
    assert!(library.cells.is_empty());
    assert!(library.cell("c").is_none());
    assert!(library.template("t").is_none());
    Ok(())
}

#[test]
fn errors_carry_the_span_of_the_offending_statement() {
    type Expected = fn(&str) -> R<LibertyError>;

    let without = |line: &str| UNITS.replace(line, "");
    let units = |old: &str, new: &str| UNITS.replace(old, new);

    let cases: Vec<(&str, String, Expected)> = vec![
        // Units.
        (
            "an unknown unit string",
            library_with(&units("\"1ns\"", "\"1 parsec\""), ""),
            |src| {
                Ok(LibertyError::UnknownUnit {
                    text: "1 parsec".to_owned(),
                    span: span_of(src, "\"1 parsec\"", 0)?,
                })
            },
        ),
        (
            "an unknown unit in a unit pair",
            library_with(&units("(1, pf)", "(1, furlong)"), ""),
            |src| {
                Ok(LibertyError::UnknownUnit {
                    text: "furlong".to_owned(),
                    span: span_of(src, "furlong", 0)?,
                })
            },
        ),
        (
            "a unit of another quantity",
            library_with(&units("(1, pf)", "(1, ns)"), ""),
            |src| {
                Ok(LibertyError::UnknownUnit {
                    text: "ns".to_owned(),
                    span: span_of(src, "ns", 1)?,
                })
            },
        ),
        (
            "a unit that scales to zero",
            library_with(&units("\"1ns\"", "\"0ns\""), ""),
            |src| {
                Ok(LibertyError::UnknownUnit {
                    text: "0ns".to_owned(),
                    span: span_of(src, "\"0ns\"", 0)?,
                })
            },
        ),
        (
            "a unit pair with three values",
            library_with(&units("(1, pf)", "(1, pf, 3)"), ""),
            |src| {
                Ok(LibertyError::AttributeForm {
                    attribute: "capacitive_load_unit",
                    span: span_of(src, "capacitive_load_unit (1, pf, 3);", 0)?,
                })
            },
        ),
        (
            "a unit pair without values",
            library_with(&units("(1, pf)", "()"), ""),
            |src| {
                Ok(LibertyError::AttributeForm {
                    attribute: "capacitive_load_unit",
                    span: span_of(src, "capacitive_load_unit ();", 0)?,
                })
            },
        ),
        (
            "a unit pair whose number is not a number",
            library_with(&units("(1, pf)", "(x, pf)"), ""),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "x".to_owned(),
                    span: span_of(src, "x", 0)?,
                })
            },
        ),
        (
            "a unit pair whose number is negative",
            library_with(&units("(1, pf)", "(-1, pf)"), ""),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "-1".to_owned(),
                    span: span_of(src, "-1", 0)?,
                })
            },
        ),
        (
            "a missing string unit",
            library_with(&without("  time_unit : \"1ns\";\n"), ""),
            |src| {
                Ok(LibertyError::MissingUnit {
                    unit: "time_unit",
                    span: span_of(src, "library", 0)?,
                })
            },
        ),
        (
            "a missing pair unit",
            library_with(&without("  pulling_resistance_unit (1, kohm);\n"), ""),
            |src| {
                Ok(LibertyError::MissingUnit {
                    unit: "pulling_resistance_unit",
                    span: span_of(src, "library", 0)?,
                })
            },
        ),
        (
            "a unit given twice",
            library("  time_unit : \"1ps\";\n"),
            |src| {
                Ok(LibertyError::DuplicateAttribute {
                    attribute: "time_unit",
                    span: span_of(src, "time_unit : \"1ps\";", 0)?,
                })
            },
        ),
        // Templates.
        (
            "an unknown template variable",
            library(&template("    variable_1 : input_slew;\n    index_1 ( \"0.010, 0.100\" );\n")),
            |src| {
                Ok(LibertyError::UnknownVariable {
                    text: "input_slew".to_owned(),
                    span: span_of(src, "input_slew", 0)?,
                })
            },
        ),
        (
            "a template without variable_1",
            library(&template("    index_1 ( \"0.010, 0.100\" );\n")),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "lu_table_template",
                    attribute: "variable_1",
                    span: span_of(src, "lu_table_template", 1)?,
                })
            },
        ),
        (
            "a template without index_1",
            library(&template("    variable_1 : input_net_transition;\n")),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "lu_table_template",
                    attribute: "index_1",
                    span: span_of(src, "lu_table_template", 1)?,
                })
            },
        ),
        (
            "a template with variable_2 but no index_2",
            library(&template(
                "    variable_1 : input_net_transition;\n    variable_2 : total_output_net_capacitance;\n    index_1 ( \"0.010, 0.100\" );\n",
            )),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "lu_table_template",
                    attribute: "index_2",
                    span: span_of(src, "lu_table_template", 1)?,
                })
            },
        ),
        (
            "a template with index_2 but no variable_2",
            library(&template(
                "    variable_1 : input_net_transition;\n    index_1 ( \"0.010, 0.100\" );\n    index_2 ( \"0.010, 0.200\" );\n",
            )),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "lu_table_template",
                    attribute: "variable_2",
                    span: span_of(src, "lu_table_template", 1)?,
                })
            },
        ),
        (
            "a template with a bad axis number",
            library(&template("    variable_1 : input_net_transition;\n    index_1 ( \"0.010, 0.0x1\" );\n")),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "0.0x1".to_owned(),
                    span: span_of(src, "0.0x1", 0)?,
                })
            },
        ),
        (
            "two templates with one name",
            library(TEMPLATE),
            |src| {
                Ok(LibertyError::DuplicateName {
                    group: "lu_table_template",
                    name: "t".to_owned(),
                    span: span_of(src, "lu_table_template", 1)?,
                })
            },
        ),
        (
            "a template without a name",
            library("  lu_table_template () {\n    variable_1 : input_net_transition;\n    index_1 ( \"0.010\" );\n  }\n"),
            |src| {
                Ok(LibertyError::GroupName {
                    group: "lu_table_template",
                    span: span_of(src, "lu_table_template", 1)?,
                })
            },
        ),
        // Tables.
        (
            "too few values for the axis",
            rise_table("          values ( \"0.0213\" );\n"),
            |src| {
                Ok(LibertyError::ValueCount {
                    expected: 2,
                    found: 1,
                    span: span_of(src, "values ( \"0.0213\" );", 0)?,
                })
            },
        ),
        (
            "too many values for the axes the table gives",
            rise_table("          index_1 ( \"0.010, 0.050, 0.100\" );\n          values ( \"0.1\", \"0.2\", \"0.3\", \"0.4\" );\n"),
            |src| {
                Ok(LibertyError::ValueCount {
                    expected: 3,
                    found: 4,
                    span: span_of(src, "values ( \"0.1\", \"0.2\", \"0.3\", \"0.4\" );", 0)?,
                })
            },
        ),
        (
            "a table without values",
            rise_table("          index_1 ( \"0.010, 0.100\" );\n"),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "cell_rise",
                    attribute: "values",
                    span: span_of(src, "cell_rise", 0)?,
                })
            },
        ),
        (
            "a table that refers to no defined template",
            rise_table(VALUES).replace("cell_rise (t)", "cell_rise (nope)"),
            |src| {
                Ok(LibertyError::MissingTemplate {
                    table: "cell_rise",
                    template: "nope".to_owned(),
                    span: span_of(src, "nope", 0)?,
                })
            },
        ),
        (
            "a table with neither a template nor a namesake",
            rise_table(VALUES).replace("cell_rise (t)", "cell_rise ()"),
            |src| {
                Ok(LibertyError::MissingTemplate {
                    table: "cell_rise",
                    template: "cell_rise".to_owned(),
                    span: span_of(src, "cell_rise", 0)?,
                })
            },
        ),
        (
            "a number that is not one",
            rise_table("          values ( \"0.0213, 0.0x88\" );\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "0.0x88".to_owned(),
                    span: span_of(src, "0.0x88", 0)?,
                })
            },
        ),
        (
            "a number that is not one, on a continued line",
            rise_table("          values ( \"0.0213, \\\n            0.0x88\" );\n"),
            |src| {
                let span = span_of(src, "0.0x88", 0)?;
                assert_eq!(span.start.line, span_of(src, "values (", 0)?.start.line + 1);
                assert_eq!(span.start.col, 13);
                Ok(LibertyError::InvalidNumber {
                    text: "0.0x88".to_owned(),
                    span,
                })
            },
        ),
        (
            "a value that is not finite",
            rise_table("          values ( \"0.0213\", NaN );\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "NaN".to_owned(),
                    span: span_of(src, "NaN", 0)?,
                })
            },
        ),
        (
            "a value that overflows its unit",
            rise_table("          values ( \"1e308\", \"1e308\" );\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "1e308".to_owned(),
                    span: span_of(src, "1e308", 0)?,
                })
            },
        ),
        (
            "a backslash that continues nothing",
            rise_table("          values ( \"0.02\\13, 0.0388\" );\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "0.02\\13".to_owned(),
                    span: span_of(src, "0.02\\13", 0)?,
                })
            },
        ),
        (
            "an axis that does not run one way",
            rise_table("          index_1 ( \"0.010, 0.100, 0.050\" );\n          values ( \"0.0213\", \"0.0388\", \"0.0431\" );\n"),
            |src| {
                Ok(LibertyError::InvalidTable {
                    table: "cell_rise",
                    source: NldmError::NonIncreasingAxis { axis: 1, index: 2 },
                    span: span_of(src, "cell_rise", 0)?,
                })
            },
        ),
        (
            "an axis with one point",
            rise_table("          index_1 ( \"0.010\" );\n          values ( \"0.0213\" );\n"),
            |src| {
                Ok(LibertyError::InvalidTable {
                    table: "cell_rise",
                    source: NldmError::AxisTooShort { axis: 1, len: 1 },
                    span: span_of(src, "cell_rise", 0)?,
                })
            },
        ),
        (
            "a table named after two templates",
            rise_table(VALUES).replace("cell_rise (t)", "cell_rise (t, t)"),
            |src| {
                Ok(LibertyError::GroupName {
                    group: "cell_rise",
                    span: span_of(src, "cell_rise", 0)?,
                })
            },
        ),
        (
            "the same table twice in one arc",
            timing("        cell_rise (t) {\n          values ( \"0.0213\", \"0.0388\" );\n        }\n        cell_rise (t) {\n          values ( \"0.0213\", \"0.0388\" );\n        }\n"),
            |src| {
                Ok(LibertyError::DuplicateName {
                    group: "timing",
                    name: "cell_rise".to_owned(),
                    span: span_of(src, "cell_rise", 1)?,
                })
            },
        ),
        (
            "an index written as a simple attribute",
            rise_table("          index_1 : 0.010;\n          values ( \"0.0213\", \"0.0388\" );\n"),
            |src| {
                Ok(LibertyError::AttributeForm {
                    attribute: "index_1",
                    span: span_of(src, "index_1 : 0.010;", 0)?,
                })
            },
        ),
        (
            "values written as a simple attribute",
            rise_table("          values : 0.0213;\n"),
            |src| {
                Ok(LibertyError::AttributeForm {
                    attribute: "values",
                    span: span_of(src, "values : 0.0213;", 0)?,
                })
            },
        ),
        // Pins and cells.
        (
            "a pin without a direction",
            pin("      capacitance : 0.001;\n"),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "pin",
                    attribute: "direction",
                    span: span_of(src, "pin", 0)?,
                })
            },
        ),
        (
            "an unknown direction",
            pin("      direction : tri;\n"),
            |src| {
                Ok(LibertyError::UnknownValue {
                    attribute: "direction",
                    text: "tri".to_owned(),
                    span: span_of(src, "tri", 0)?,
                })
            },
        ),
        (
            "a pin without a name",
            cell("    pin () {\n      direction : input;\n    }\n"),
            |src| {
                Ok(LibertyError::GroupName {
                    group: "pin",
                    span: span_of(src, "pin", 0)?,
                })
            },
        ),
        (
            "two pins with one name",
            cell("    pin (A) {\n      direction : input;\n    }\n    pin (A) {\n      direction : output;\n    }\n"),
            |src| {
                Ok(LibertyError::DuplicateName {
                    group: "pin",
                    name: "A".to_owned(),
                    span: span_of(src, "pin", 1)?,
                })
            },
        ),
        (
            "an attribute given twice in a pin",
            pin("      direction : input;\n      capacitance : 0.001;\n      capacitance : 0.002;\n"),
            |src| {
                Ok(LibertyError::DuplicateAttribute {
                    attribute: "capacitance",
                    span: span_of(src, "capacitance : 0.002;", 0)?,
                })
            },
        ),
        (
            "a capacitance in group form",
            pin("      direction : input;\n      capacitance ( 0.001 );\n"),
            |src| {
                Ok(LibertyError::AttributeForm {
                    attribute: "capacitance",
                    span: span_of(src, "capacitance ( 0.001 );", 0)?,
                })
            },
        ),
        (
            "a pin number that is not finite",
            pin("      direction : input;\n      capacitance : inf;\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "inf".to_owned(),
                    span: span_of(src, "inf", 0)?,
                })
            },
        ),
        (
            "a cell without a name",
            cell("").replace("cell (c)", "cell ()"),
            |src| {
                Ok(LibertyError::GroupName {
                    group: "cell",
                    span: span_of(src, "cell", 0)?,
                })
            },
        ),
        (
            "two cells with one name",
            library("  cell (c) {\n  }\n  cell (c) {\n  }\n"),
            |src| {
                Ok(LibertyError::DuplicateName {
                    group: "cell",
                    name: "c".to_owned(),
                    span: span_of(src, "cell", 1)?,
                })
            },
        ),
        // Timing arcs.
        (
            "an unknown timing sense",
            timing("").replace("related_pin : \"A\";", "related_pin : \"A\";\n        timing_sense : unate;"),
            |src| {
                Ok(LibertyError::UnknownValue {
                    attribute: "timing_sense",
                    text: "unate".to_owned(),
                    span: span_of(src, "unate", 0)?,
                })
            },
        ),
        (
            "an unknown timing type",
            timing("").replace("related_pin : \"A\";", "related_pin : \"A\";\n        timing_type : setup;"),
            |src| {
                Ok(LibertyError::UnknownValue {
                    attribute: "timing_type",
                    text: "setup".to_owned(),
                    span: span_of(src, "setup", 0)?,
                })
            },
        ),
        (
            "several related pins",
            timing("").replace("related_pin : \"A\";", "related_pin ( \"A\", \"B\" );"),
            |src| {
                Ok(LibertyError::AttributeForm {
                    attribute: "related_pin",
                    span: span_of(src, "related_pin ( \"A\", \"B\" );", 0)?,
                })
            },
        ),
    ];

    let mut seen = std::collections::BTreeSet::new();
    for (name, src, expected) in &cases {
        assert!(seen.insert(*name), "two cases named {name:?}");
        let got = load(src).err();
        let wanted = expected(src);
        match wanted {
            Ok(expected) => assert_eq!(got, Some(expected), "{name}:\n{src}"),
            Err(why) => {
                panic!("{name}: its expected error is not well-formed ({why}); got {got:?}\n{src}")
            }
        }
    }
    assert_eq!(cases.len(), 47, "every case above ran");
}

#[test]
fn errors_display_like_compiler_diagnostics() {
    let src = rise_table(VALUES).replace("cell_rise (t)", "cell_rise (nope)");
    let error = load(&src).expect_err("no template `nope`");
    assert_eq!(
        error.to_string(),
        format!(
            "{}: {}",
            span_of(&src, "nope", 0).unwrap().start,
            "no lu_table_template named \"nope\", referenced by cell_rise"
        )
    );
    assert_eq!(error.span(), span_of(&src, "nope", 0).unwrap());
    assert!(std::error::Error::source(&error).is_none());

    let src = rise_table("          index_1 ( \"0.010, 0.100, 0.050\" );\n          values ( \"0.0213\", \"0.0388\", \"0.0431\" );\n");
    let error = load(&src).expect_err("a zig-zag axis");
    assert_eq!(
        error.to_string(),
        format!(
            "{}: {}",
            span_of(&src, "cell_rise", 0).unwrap().start,
            "cell_rise: axis 1 point 2 is not greater than its predecessor"
        )
    );
    let source = std::error::Error::source(&error).expect("InvalidTable has a source");
    assert!(source.is::<NldmError>());

    let src = "library (demo) {\n  time_unit : \"1ns\"\n}\n";
    let error = load(src).expect_err("a missing ';'");
    let LibertyError::Parse(parse_error) = &error else {
        panic!("expected a parse error, got {error:?}");
    };
    assert_eq!(parse_error, &parse(src).expect_err("should not parse"));
    assert_eq!(error.span(), parse_error.span);
    let source = std::error::Error::source(&error).expect("Parse has a source");
    assert!(source.is::<chronos::liberty::ParseError>());
}

#[test]
fn a_file_without_exactly_one_library_group_is_rejected() {
    let src = "define (x) { a : 1; }\n";
    assert_eq!(
        load(src).err(),
        Some(LibertyError::NoLibrary { span: whole(src) })
    );

    let src = format!("library (one) {{\n{UNITS}}}\nlibrary (two) {{\n{UNITS}}}\n");
    assert_eq!(
        load(&src).err(),
        Some(LibertyError::DuplicateLibrary {
            span: span_of(&src, "library", 1).unwrap()
        })
    );

    let src = format!("library () {{\n{UNITS}}}\n");
    assert_eq!(
        load(&src).err(),
        Some(LibertyError::GroupName {
            group: "library",
            span: span_of(&src, "library", 0).unwrap()
        })
    );

    let src = format!("library (one, two) {{\n{UNITS}}}\n");
    assert_eq!(
        load(&src).err(),
        Some(LibertyError::GroupName {
            group: "library",
            span: span_of(&src, "library", 0).unwrap()
        })
    );
}

#[test]
fn values_read_the_same_however_their_list_is_laid_out() -> R<()> {
    let reference = read_rise(&load(&rise_table(
        "          values ( \"0.0213, 0.0388\" );\n",
    ))?)?;
    for values in [
        // A `\` that ends the line inside a string continues the list.
        "          values ( \"0.0213, \\\n            0.0388\" );\n",
        "          values ( \"0.0213, \\\r\n            0.0388\" );\n",
        "          values ( \"0.0213, \\\r\n0.0388\" );\n",
        "          values ( \"0.0213\\\n, 0.0388\" );\n",
        // Bare words, continuations between them, and no commas at all.
        "          values ( \"0.0213\", 0.0388 );\n",
        "          values ( \\\n            0.0213, \\\n            0.0388 \\\n          );\n",
        "          values ( \"0.0213 0.0388\" );\n",
        "          values (\"0.0213\",\"0.0388\");\n",
        // Exponent notation, with trailing zeros that only shift the point.
        "          values ( 2.13e-2, 3.8800e-2 );\n",
    ] {
        let got = read_rise(&load(&rise_table(values))?)?;
        assert_eq!(got, reference, "{values}");
    }
    Ok(())
}

/// The axis and the values of the `cell_rise` table of the output pin `A`
/// that `rise_table` writes.
fn read_rise(library: &Library) -> R<(Vec<f64>, Vec<f64>)> {
    let table = table(
        &cell_of(library, "c")?.pin("A").ok_or("no pin A")?.timing[0].cell_rise,
        "cell_rise",
    )?;
    Ok((one(table).0.to_vec(), one(table).1.to_vec()))
}

#[test]
fn every_truncation_of_a_fixture_loads_or_errors_without_panicking() -> R<()> {
    for name in [SYNTHETIC, IHP_EXCERPT, ALTERNATE, BUS_BUNDLE] {
        let src = fixture(name)?;
        assert!(load(&src).is_ok(), "{name}");

        let (mut whole, mut cut) = (0, 0);
        for (offset, _) in src.char_indices() {
            let outcome = parse(&src[..offset])
                .map_err(LibertyError::from)
                .and_then(|file| Library::from_ast(&file));
            match outcome {
                Ok(library) => {
                    assert_eq!(
                        library.cells.len(),
                        count_groups(&src, "  cell ("),
                        "{name}"
                    );
                    whole += 1;
                }
                Err(error) => {
                    assert!(error.span().end.offset <= offset, "{name}: {error}");
                    assert!(!error.to_string().is_empty(), "{name}");
                    cut += 1;
                }
            }
        }
        assert_eq!(
            whole, 1,
            "{name}: only the text without its final newline loads"
        );
        assert!(cut > 900, "{name}: {cut}");
    }
    Ok(())
}

/// How often `text` occurs in `src`, counted without any parser.
fn count_groups(src: &str, text: &str) -> usize {
    src.lines().filter(|line| line.starts_with(text)).count()
}

#[test]
fn every_spelling_of_a_unit_gives_the_same_exact_scale() -> R<()> {
    let times = [
        "\"1ns\"",
        "\"1000ps\"",
        "\"1e3ps\"",
        "\"1NS\"",
        "\"1nS\"",
        "\"1.0ns\"",
        "\"1000000fs\"",
        "\"1e-9s\"",
        "\"1nsec\"",
        "\"1000psec\"",
    ];
    let caps = [
        "(1, ff)",
        "(1.0, ff)",
        "(1, fF)",
        "(0.001, pf)",
        "(1e-3, pf)",
        "\"1ff\"",
    ];
    let build = |time: &str, cap: &str| {
        format!(
            "library (u) {{\n  time_unit : {time};\n  capacitive_load_unit {cap};\n  voltage_unit : \"1V\";\n  current_unit : \"1A\";\n  pulling_resistance_unit (1, ohm);\n  leakage_power_unit : \"1W\";\n{GRID}  cell (c) {{\n    pin (A) {{ direction : input; capacitance : 0.001; max_transition : 0.001; }}\n    pin (Y) {{\n      direction : output;\n      timing () {{\n        related_pin : \"A\";\n        cell_rise (t) {{\n{VALUES}        }}\n      }}\n    }}\n  }}\n}}\n"
        )
    };
    let check = |src: &str, what: &str| -> R<()> {
        let library = load(src)?;
        assert_eq!(library.units.time.factor(), 1000.0, "{what}");
        assert_eq!(library.units.capacitance.factor(), 1.0, "{what}");
        let cell = cell_of(&library, "c")?;
        let a = pin_of(cell, "A")?;
        assert_eq!(a.capacitance, Some(0.001), "{what}");
        assert_eq!(a.max_transition, Some(1.0), "{what}");
        let y = pin_of(cell, "Y")?;
        assert_eq!(
            two(table(&y.timing[0].cell_rise, "cell_rise")?).2,
            [21.3, 38.8, 25.5, 43.1],
            "{what}"
        );
        let rise = two(table(&y.timing[0].cell_rise, "cell_rise")?);
        // Loads are in femtofarads here, the unit being (1, ff).
        assert_eq!(
            (rise.0, rise.1),
            ([10.0, 100.0].as_slice(), [0.01, 0.2].as_slice()),
            "{what}"
        );
        Ok(())
    };
    for time in times {
        let cap = "(1, ff)";
        check(&build(time, cap), &format!("time_unit {time}"))?;
    }
    for cap in caps {
        let time = "\"1ns\"";
        let src = match cap {
            "\"1ff\"" => build(time, cap).replace(
                "capacitive_load_unit \"1ff\"",
                "capacitive_load_unit : \"1ff\"",
            ),
            _ => build(time, cap),
        };
        check(&src, &format!("capacitive_load_unit {cap}"))?;
    }
    Ok(())
}

/// A `power_lut_template` group named `name` with `items` in it.
fn power_template(name: &str, items: &str) -> String {
    format!("  power_lut_template ({name}) {{\n{items}  }}\n")
}

/// A power template over the input transition time alone, named `slew`.
const POWER_SLEW: &str = "  power_lut_template (slew) {\n    variable_1 : input_transition_time;\n    index_1 (\"0.010, 0.100\");\n  }\n";

/// A power template over the input transition time and the output load,
/// named `slew_load`.
const POWER_GRID: &str = "  power_lut_template (slew_load) {\n    variable_1 : input_transition_time;\n    variable_2 : total_output_net_capacitance;\n    index_1 (\"0.010, 0.100\");\n    index_2 (\"0.010, 0.200\");\n  }\n";

/// A table unit of 100 fF × (1 V)² = 100 fJ and a leakage unit of 1 mW.
const UNITS_HUNDRED_FF: &str = "  time_unit : \"10ps\";\n  capacitive_load_unit (100, ff);\n  voltage_unit : \"1V\";\n  current_unit : \"1A\";\n  pulling_resistance_unit (1, ohm);\n  leakage_power_unit : \"1mW\";\n";

/// A table unit of 1 pF × (100 mV)² = 10 fJ and a leakage unit of 1 pW.
const UNITS_LOW_VOLTAGE: &str = "  time_unit : \"1ns\";\n  capacitive_load_unit (1, pf);\n  voltage_unit : \"100mV\";\n  current_unit : \"1uA\";\n  pulling_resistance_unit (10, ohm);\n  leakage_power_unit : \"1pW\";\n";

/// The Liberty User Guide's example table unit of 1 fF × (1 V)² = 1 fJ.
const UNITS_FEMTOFARAD: &str = "  time_unit : \"1ns\";\n  capacitive_load_unit (1, ff);\n  voltage_unit : \"1V\";\n  current_unit : \"1mA\";\n  pulling_resistance_unit (1, kohm);\n  leakage_power_unit : \"nW\";\n";

/// The body of an `internal_power` group with a two-dimensional `rise_power`
/// table, a one-dimensional `fall_power` table and a scalar `power` table,
/// for a library whose energy unit is the picojoule.
const POWERED: &str = "        when : \"!A\";\n        related_pg_pin : \"VDD\";\n        rise_power (slew_load) {\n          values ( \"0.0011, 0.0019\", \"0.0012, 0.0020\" );\n        }\n        fall_power (slew) {\n          values ( \"0.0015, 0.0025\" );\n        }\n        power (scalar) {\n          values ( \"0.0017\" );\n        }\n";

/// An `internal_power` group related to `A`, as it sits in a pin group,
/// whose body is `body`.
fn internal_power(body: &str) -> String {
    format!("      internal_power () {{\n        related_pin : \"A\";\n{body}      }}\n")
}

/// An output pin `A` whose `internal_power` group holds `body`.
fn powered_pin(body: &str) -> String {
    format!(
        "    pin (A) {{\n      direction : output;\n{}\n    }}\n",
        internal_power(body)
    )
}

/// A library with `UNITS`, the two power templates above and one cell whose
/// input `I` has no power and whose pin `A` holds `body` in its
/// `internal_power` group.
fn powered(body: &str) -> String {
    library(&format!(
        "{POWER_SLEW}{POWER_GRID}  cell (c) {{\n    pin (I) {{ direction : input; }}\n{}}}",
        powered_pin(body)
    ))
}

/// The `n`th `internal_power` group of `pin`, which has exactly `n + 1`.
fn power(pin: &Pin, n: usize) -> R<&InternalPower> {
    assert_eq!(
        pin.internal_power.len(),
        n + 1,
        "internal_power groups of pin {}",
        pin.name
    );
    Ok(&pin.internal_power[n])
}

/// The NLDM table in `slot`, named `name`, which the power group must give
/// over a template.
fn lookup<'a>(slot: &'a Option<PowerTable>, name: &str) -> R<&'a Table> {
    match slot.as_ref() {
        Some(PowerTable::Table(table)) => Ok(table),
        Some(PowerTable::Scalar(_)) => Err(format!("{name} is a scalar table").into()),
        None => Err(format!("no {name} table").into()),
    }
}

#[test]
fn a_cell_reads_its_leakage_power_in_watts() -> R<()> {
    let library = load(&cell(
        "    cell_leakage_power : 0.42;\n    leakage_power () {\n      value : 0.31;\n      when : \"!A\";\n      related_pg_pin : \"VDD\";\n    }\n    leakage_power () {\n      related_pg_pin : VSS;\n      value : 0.27;\n      when : A&B;\n    }\n    pin (A) {\n      direction : input;\n    }\n",
    ))?;
    let c = cell_of(&library, "c")?;
    // The library's leakage_power_unit is the nanowatt.
    assert_eq!(c.cell_leakage_power, Some(4.2e-10));
    let names: Vec<_> = c.pins.iter().map(|pin| pin.name.as_str()).collect();
    assert_eq!(names, ["A"], "a leakage_power group is not a pin");

    assert_eq!(c.leakage_power.len(), 2);
    let first = c
        .leakage_power
        .first()
        .ok_or("a first leakage_power group")?;
    assert_eq!(
        (
            first.value,
            first.when.as_deref(),
            first.related_pg_pin.as_deref()
        ),
        (3.1e-10, Some("!A"), Some("VDD"))
    );
    let last = c.leakage_power.last().ok_or("a last leakage_power group")?;
    // The condition stays as written, interpreted by nothing here.
    assert_eq!(
        (
            last.value,
            last.when.as_deref(),
            last.related_pg_pin.as_deref()
        ),
        (2.7e-10, Some("A&B"), Some("VSS"))
    );
    Ok(())
}

#[test]
fn a_pin_reads_its_internal_power_tables_in_femtojoules() -> R<()> {
    let library = load(&powered(POWERED))?;
    let names: Vec<_> = library
        .power_templates
        .iter()
        .map(|template| template.name.as_str())
        .collect();
    assert_eq!(names, ["slew", "slew_load"]);
    let grid = library
        .power_template("slew_load")
        .ok_or("no slew_load power template")?;
    assert_eq!(grid.variable_1, Variable::InputTransitionTime);
    assert_eq!(grid.variable_2, Some(Variable::TotalOutputNetCapacitance));
    assert_eq!(grid.index_1, [10.0, 100.0]);
    assert_eq!(grid.index_2.as_deref(), Some([10.0, 200.0].as_slice()));
    assert!(library.power_template("t").is_none());
    assert!(library.power_template("scalar").is_none());
    // A power template is not a timing template.
    assert!(library.template("slew_load").is_none());
    let names: Vec<_> = library
        .templates
        .iter()
        .map(|template| template.name.as_str())
        .collect();
    assert_eq!(names, ["t"]);

    let c = cell_of(&library, "c")?;
    assert!(pin_of(c, "I")?.internal_power.is_empty());
    let a = pin_of(c, "A")?;
    assert!(a.timing.is_empty());
    let group = power(a, 0)?;
    assert_eq!(group.related_pin.as_deref(), Some("A"));
    assert_eq!(group.when.as_deref(), Some("!A"));
    assert_eq!(group.related_pg_pin.as_deref(), Some("VDD"));

    // A 1 V, 1 pF library writes an energy in pJ: 1000 fJ to a unit.
    let rise = lookup(&group.rise_power, "rise_power")?;
    assert_eq!(rise.variable_1(), Some(Variable::InputTransitionTime));
    assert_eq!(rise.variable_2(), Some(Variable::TotalOutputNetCapacitance));
    assert_eq!(
        two(rise),
        (
            [10.0, 100.0].as_slice(),
            [10.0, 200.0].as_slice(),
            [1.1, 1.9, 1.2, 2.0].as_slice()
        )
    );
    let fall = lookup(&group.fall_power, "fall_power")?;
    assert_eq!(fall.variable_1(), Some(Variable::InputTransitionTime));
    assert_eq!(fall.variable_2(), None);
    assert_eq!(one(fall), ([10.0, 100.0].as_slice(), [1.5, 2.5].as_slice()));
    // The predefined `scalar` template holds one value and no axis.
    assert_eq!(group.power, Some(PowerTable::Scalar(1.7)));
    Ok(())
}

#[test]
fn power_tables_evaluate_through_the_nldm_evaluator() -> R<()> {
    let library = load(&powered(POWERED))?;
    let group = power(pin_of(cell_of(&library, "c")?, "A")?, 0)?;
    let rise = lookup(&group.rise_power, "rise_power")?;
    let fall = lookup(&group.fall_power, "fall_power")?;

    for (slew, load, energy) in [
        (10.0, 10.0, 1.1),
        (10.0, 200.0, 1.9),
        (100.0, 10.0, 1.2),
        (100.0, 200.0, 2.0),
    ] {
        assert_eq!(rise.eval(slew, load), energy, "slew {slew}, load {load}");
        assert_eq!(
            group.rise_power.as_ref().map(|t| t.eval(slew, load)),
            Some(energy)
        );
    }
    // Halfway along each axis, by hand: along the slew at either load, then
    // between the two.
    let at_low_load = 1.1 + 0.5 * (1.2 - 1.1);
    let at_high_load = 1.9 + 0.5 * (2.0 - 1.9);
    let expected = at_low_load + 0.5 * (at_high_load - at_low_load);
    let got = rise.eval(55.0, 105.0);
    assert!((got - expected).abs() < 1e-9, "got {got}, want {expected}");
    assert!((got - 1.55).abs() < 1e-9, "got {got}");

    assert_eq!(fall.eval(10.0, 0.0), 1.5);
    assert_eq!(fall.eval(100.0, 1e9), 2.5);
    // Halfway in slew, and twice the axis beyond its end: 1.5 + 2 x 1.0.
    let got = fall.eval(55.0, 0.0);
    assert!((got - 2.0).abs() < 1e-9, "got {got}");
    let got = fall.eval(190.0, 0.0);
    assert!((got - 3.5).abs() < 1e-9, "got {got}");

    // A scalar answers the same at every point.
    let scalar = group.power.as_ref().ok_or("a power table")?;
    assert_eq!(scalar.eval(0.0, 0.0), 1.7);
    assert_eq!(scalar.eval(f64::NAN, -7.0), 1.7);
    Ok(())
}

#[test]
fn internal_power_and_leakage_scale_with_the_library_units() -> R<()> {
    // The energy unit is capacitive_load_unit × voltage_unit²,
    // by the Liberty User Guide (Vol. 1, ch. 8, "Defining
    // Internal Power Groups"), and the values of its leakage attributes are in
    // its leakage_power_unit. Each row is one unit set, the table values and
    // the leakage values written in it, and what they come to by hand.
    struct Case {
        units: &'static str,
        row: &'static str,
        last_row: &'static str,
        scalar: &'static str,
        cell_leakage: &'static str,
        state_leakage: &'static str,
        /// Femtojoules in one table unit, and picoseconds and femtofarads in
        /// one unit of each axis.
        table_unit_fj: f64,
        slew_ps: [f64; 2],
        load_ff: [f64; 2],
        /// Watts in the cell's leakage and in the state's.
        cell_w: f64,
        state_w: f64,
    }
    let cases = [
        // 100 fF × (1 V)² = 100 fJ, so 0.011 is 1.1 fJ and 0.017 is 1.7 fJ;
        // 10 ps and 100 fF make 0.010 the 0.1 ps and the 1 fF; 2.5 mW is
        // 2.5e-3 W and 3.5 mW is 3.5e-3 W.
        Case {
            units: UNITS_HUNDRED_FF,
            row: "\"0.011, 0.019\"",
            last_row: "\"0.012, 0.020\"",
            scalar: "\"0.017\"",
            cell_leakage: "2.5",
            state_leakage: "3.5",
            table_unit_fj: 100.0,
            slew_ps: [0.1, 1.0],
            load_ff: [1.0, 20.0],
            cell_w: 2.5e-3,
            state_w: 3.5e-3,
        },
        // 1 pF × (100 mV)² = 10 fJ, so 0.11 is 1.1 fJ and 0.17 is 1.7 fJ;
        // 2500 pW is 2.5e-9 W and 3500 pW is 3.5e-9 W.
        Case {
            units: UNITS_LOW_VOLTAGE,
            row: "\"0.11, 0.19\"",
            last_row: "\"0.12, 0.20\"",
            scalar: "\"0.17\"",
            cell_leakage: "2500",
            state_leakage: "3500",
            table_unit_fj: 10.0,
            slew_ps: [10.0, 100.0],
            load_ff: [10.0, 200.0],
            cell_w: 2.5e-9,
            state_w: 3.5e-9,
        },
        // The User Guide's own pair, 1 ff at 1 V, makes a unit 10^-15 joule,
        // so 1.1 is 1.1 fJ and 1.7 is 1.7 fJ; 2.5e6 nW is 2.5e-3 W and 3.5e6 nW
        // is 3.5e-3 W.
        Case {
            units: UNITS_FEMTOFARAD,
            row: "\"1.1, 1.9\"",
            last_row: "\"1.2, 2.0\"",
            scalar: "\"1.7\"",
            cell_leakage: "2.5e6",
            state_leakage: "3.5e6",
            table_unit_fj: 1.0,
            slew_ps: [10.0, 100.0],
            load_ff: [0.01, 0.2],
            cell_w: 2.5e-3,
            state_w: 3.5e-3,
        },
    ];
    for case in &cases {
        let Case {
            units,
            row,
            last_row,
            scalar,
            cell_leakage,
            state_leakage,
            table_unit_fj,
            slew_ps,
            load_ff,
            cell_w,
            state_w,
        } = case;
        let src = library_with(
            units,
            &format!(
                "{POWER_GRID}  cell (c) {{\n    cell_leakage_power : {cell_leakage};\n    leakage_power () {{\n      value : {state_leakage};\n      when : \"!A\";\n    }}\n    pin (Y) {{\n      direction : output;\n      internal_power () {{\n        related_pin : \"A\";\n        rise_power (slew_load) {{\n          values ( {row}, {last_row} );\n        }}\n        fall_power (scalar) {{\n          values ( {scalar} );\n        }}\n      }}\n    }}\n  }}\n"
            ),
        );
        let library = load(&src)?;
        assert_eq!(library.units.energy().factor(), *table_unit_fj, "{units}");
        let c = cell_of(&library, "c")?;
        assert_eq!(c.cell_leakage_power, Some(*cell_w), "{units}");
        assert_eq!(c.leakage_power.len(), 1, "{units}");
        assert_eq!(c.leakage_power[0].value, *state_w, "{units}");
        let group = power(pin_of(c, "Y")?, 0)?;
        let rise = lookup(&group.rise_power, "rise_power")?;
        assert_eq!(
            two(rise),
            (
                slew_ps.as_slice(),
                load_ff.as_slice(),
                [1.1, 1.9, 1.2, 2.0].as_slice()
            ),
            "{units}: the same energies whatever they are written in"
        );
        assert_eq!(group.fall_power, Some(PowerTable::Scalar(1.7)), "{units}");
    }
    Ok(())
}

#[test]
fn a_power_table_borrows_its_template_axes_or_overrides_them() -> R<()> {
    let library = load(&powered(
        "        rise_power (slew_load) {\n          index_1 ( \"0.050, 0.200\" );\n          index_2 ( \"0.020, 0.400\" );\n          values ( \"0.001, 0.002\", \"0.003, 0.004\" );\n        }\n        fall_power (slew_load) {\n          values ( \"0.0011, 0.0019\", \"0.0012, 0.0020\" );\n        }\n        power (slew_load) {\n          index_1 ( \"0.100, 0.010\" );\n          index_2 ( \"0.200, 0.010\" );\n          values ( \"0.0020, 0.0012\", \"0.0019, 0.0011\" );\n        }\n",
    ))?;
    let group = power(pin_of(cell_of(&library, "c")?, "A")?, 0)?;

    let rise = lookup(&group.rise_power, "rise_power")?;
    assert_eq!(
        two(rise),
        (
            [50.0, 200.0].as_slice(),
            [20.0, 400.0].as_slice(),
            [1.0, 2.0, 3.0, 4.0].as_slice()
        )
    );
    assert_eq!(rise.eval(50.0, 20.0), 1.0);
    assert_eq!(rise.eval(200.0, 400.0), 4.0);

    // The axes the table does not give come from the template.
    let fall = lookup(&group.fall_power, "fall_power")?;
    assert_eq!(
        two(fall),
        (
            [10.0, 100.0].as_slice(),
            [10.0, 200.0].as_slice(),
            [1.1, 1.9, 1.2, 2.0].as_slice()
        )
    );

    // Axes that run from high to low are reversed with their rows and
    // columns, as for a timing table.
    let both = lookup(&group.power, "power")?;
    assert_eq!(
        two(both),
        (
            [10.0, 100.0].as_slice(),
            [10.0, 200.0].as_slice(),
            [1.1, 1.9, 1.2, 2.0].as_slice()
        )
    );
    assert_eq!(both.eval(10.0, 10.0), 1.1);
    assert_eq!(both.eval(100.0, 200.0), 2.0);
    Ok(())
}

#[test]
fn the_power_only_template_variables_are_read() -> R<()> {
    let library = load(&library(&format!(
        "{}  cell (c) {{\n{}}}",
        power_template(
            "q",
            "    variable_1 : equal_or_opposite_output_net_capacitance;\n    variable_2 : input_transition_time;\n    index_1 ( \"0.010, 0.100\" );\n    index_2 ( \"0.050, 0.500\" );\n"
        ),
        powered_pin(
            "        rise_power (q) {\n          values ( \"0.0011, 0.0019\", \"0.0012, 0.0020\" );\n        }\n"
        )
    )))?;
    let q = library.power_template("q").ok_or("no q power template")?;
    assert_eq!(q.variable_1, Variable::EqualOrOppositeOutputNetCapacitance);
    assert_eq!(q.variable_2, Some(Variable::InputTransitionTime));
    // Both stand for the same quantities as their timing names.
    assert_eq!(
        Variable::InputTransitionTime.quantity(),
        Variable::InputNetTransition.quantity()
    );
    assert_eq!(
        Variable::EqualOrOppositeOutputNetCapacitance.quantity(),
        Variable::TotalOutputNetCapacitance.quantity()
    );
    assert_eq!(
        library.units.scale(q.variable_1.quantity()),
        library.units.capacitance
    );

    let rise = lookup(
        &power(pin_of(cell_of(&library, "c")?, "A")?, 0)?.rise_power,
        "rise_power",
    )?;
    assert_eq!(
        rise.variable_1(),
        Some(Variable::EqualOrOppositeOutputNetCapacitance)
    );
    assert_eq!(rise.variable_2(), Some(Variable::InputTransitionTime));
    assert_eq!(
        two(rise),
        (
            [10.0, 100.0].as_slice(),
            [50.0, 500.0].as_slice(),
            [1.1, 1.9, 1.2, 2.0].as_slice()
        )
    );
    Ok(())
}

#[test]
fn a_power_table_may_name_a_timing_template() -> R<()> {
    // A power table names a power_lut_template; a lu_table_template of that
    // name serves one as well, the two groups having the same form.
    let src = library(&format!(
        "  cell (c) {{\n{}}}",
        powered_pin(
            "        rise_power (t) {\n          values ( \"0.0011, 0.0019\" );\n        }\n"
        )
    ));
    let first = load(&src)?;
    assert!(first.power_templates.is_empty());
    let group = power(pin_of(cell_of(&first, "c")?, "A")?, 0)?;
    let rise = lookup(&group.rise_power, "rise_power")?;
    assert_eq!(rise.variable_1(), Some(Variable::InputNetTransition));
    assert_eq!(one(rise), ([10.0, 100.0].as_slice(), [1.1, 1.9].as_slice()));

    // Of two templates with one name, each kind of table reads its own.
    let src = library(&format!(
        "{}  lu_table_template (x) {{\n    variable_1 : input_net_transition;\n    index_1 ( \"0.010, 0.100\" );\n  }}\n  cell (c) {{\n    pin (A) {{\n      direction : output;\n      internal_power () {{\n        related_pin : \"A\";\n        rise_power (x) {{\n          values ( \"0.0011, 0.0019\" );\n        }}\n      }}\n      timing () {{\n        related_pin : \"A\";\n        cell_rise (x) {{\n          values ( \"0.0213, 0.0388\" );\n        }}\n      }}\n    }}\n  }}\n",
        power_template(
            "x",
            "    variable_1 : input_transition_time;\n    index_1 ( \"0.020, 0.200\" );\n"
        )
    ));
    let library = load(&src)?;
    let a = pin_of(cell_of(&library, "c")?, "A")?;
    let (slew, _, energy) = two_or_one(lookup(&power(a, 0)?.rise_power, "rise_power")?);
    assert_eq!(
        (slew, energy),
        ([20.0, 200.0].as_slice(), [1.1, 1.9].as_slice())
    );
    let (slew, _, delay) = two_or_one(table(&arc(a, 0)?.cell_rise, "cell_rise")?);
    assert_eq!(
        (slew, delay),
        ([10.0, 100.0].as_slice(), [21.3, 38.8].as_slice())
    );
    Ok(())
}

/// The first axis and the values of a table of either dimension.
fn two_or_one(table: &Table) -> (&[f64], &[f64], &[f64]) {
    match table {
        Table::One { table, .. } => (table.axis(), &[], table.values()),
        Table::Two { table, .. } => (table.axis1(), table.axis2(), table.values()),
        Table::Scalar(_) => panic!("expected a table with an axis"),
    }
}

#[test]
fn the_synthetic_fixture_reads_the_power_groups_it_carries() -> R<()> {
    let library = load(&fixture(SYNTHETIC)?)?;
    assert!(library.power_templates.is_empty());

    let inv = cell_of(&library, "inv_1")?;
    assert_eq!(inv.cell_leakage_power, None);
    assert_eq!(inv.leakage_power.len(), 1);
    // 0.42 in the library's nW.
    assert_eq!(
        (
            inv.leakage_power[0].value,
            inv.leakage_power[0].when.as_deref()
        ),
        (4.2e-10, Some("!A"))
    );
    assert_eq!(inv.leakage_power[0].related_pg_pin, None);
    assert!(pin_of(inv, "A")?.internal_power.is_empty());
    // The fall_power table names the timing template delay_2x2, whose two
    // axes it gives again; its pJ are 1000 fJ each.
    let group = power(pin_of(inv, "Y")?, 0)?;
    assert_eq!(group.related_pin.as_deref(), Some("A"));
    assert!(group.when.is_none() && group.related_pg_pin.is_none());
    assert!(group.rise_power.is_none());
    assert!(group.power.is_none());
    let fall = lookup(&group.fall_power, "fall_power")?;
    assert_eq!(fall.variable_1(), Some(Variable::InputNetTransition));
    assert_eq!(fall.variable_2(), Some(Variable::TotalOutputNetCapacitance));
    assert_eq!(
        two(fall),
        (
            [10.0, 100.0].as_slice(),
            [10.0, 200.0].as_slice(),
            [1.1, 1.9, 1.2, 2.0].as_slice()
        )
    );
    assert_eq!(fall.eval(10.0, 10.0), 1.1);
    assert_eq!(fall.eval(100.0, 200.0), 2.0);

    for name in ["nand2_1", "dfr_1"] {
        let cell = cell_of(&library, name)?;
        assert_eq!(cell.cell_leakage_power, None, "{name}");
        assert!(cell.leakage_power.is_empty(), "{name}");
        for pin in &cell.pins {
            assert!(pin.internal_power.is_empty(), "{name}/{}", pin.name);
        }
    }
    Ok(())
}

#[test]
fn the_ihp_excerpt_reads_its_power_data() -> R<()> {
    let library = load(&fixture(IHP_EXCERPT)?)?;

    // The excerpt's power template names the input transition time as a
    // power_lut_template does.
    let names: Vec<_> = library
        .power_templates
        .iter()
        .map(|template| template.name.as_str())
        .collect();
    assert_eq!(names, ["POWER_7x7ds1"]);
    let power_template = library
        .power_template("POWER_7x7ds1")
        .ok_or("no POWER_7x7ds1")?;
    assert_eq!(power_template.variable_1, Variable::InputTransitionTime);
    assert_eq!(
        power_template.variable_2,
        Some(Variable::TotalOutputNetCapacitance)
    );
    let slews = [18.6, 96.6, 174.0, 329.4, 640.8, 1263.0, 2507.4];
    let loads = [1.0, 23.4, 39.0, 64.8, 108.0, 180.0, 300.0];
    assert_eq!(power_template.index_1.as_slice(), slews);
    assert_eq!(power_template.index_2.as_deref(), Some(loads.as_slice()));
    assert!(library.template("POWER_7x7ds1").is_none());

    // The library's leakage_power_unit is the pW, and its energies are in pJ,
    // since 1 pF × (1 V)² = 1 pJ.
    assert_eq!(library.units.energy().factor(), 1000.0);
    let cell = cell_of(&library, "sg13g2_buf_1")?;
    assert_eq!(cell.cell_leakage_power, Some(290.438e-12));
    assert_eq!(cell.leakage_power.len(), 2);
    assert_eq!(
        (
            cell.leakage_power[0].value,
            cell.leakage_power[0].when.as_deref()
        ),
        (310.136e-12, Some("!A&!X"))
    );
    assert_eq!(
        (
            cell.leakage_power[1].value,
            cell.leakage_power[1].when.as_deref()
        ),
        (270.74e-12, Some("A&X"))
    );
    assert!(cell
        .leakage_power
        .iter()
        .all(|leak| leak.related_pg_pin.is_none()));

    assert!(pin_of(cell, "A")?.internal_power.is_empty());
    let group = power(pin_of(cell, "X")?, 0)?;
    assert_eq!(group.related_pin.as_deref(), Some("A"));
    assert!(group.power.is_none());
    let rise = lookup(&group.rise_power, "rise_power")?;
    let fall = lookup(&group.fall_power, "fall_power")?;
    for (table, name) in [(rise, "rise_power"), (fall, "fall_power")] {
        assert_eq!(
            table.variable_1(),
            Some(Variable::InputTransitionTime),
            "{name}"
        );
        assert_eq!(
            table.variable_2(),
            Some(Variable::TotalOutputNetCapacitance),
            "{name}"
        );
        let (axis_1, axis_2, values) = two(table);
        assert_eq!(
            (axis_1, axis_2),
            (slews.as_slice(), loads.as_slice()),
            "{name}"
        );
        assert_eq!(values.len(), 49, "{name}");
    }
    assert_eq!(
        &two(rise).2[..7],
        [8.83352, 9.47546, 9.4842, 9.37239, 9.23548, 8.88482, 8.35182]
    );
    assert_eq!(
        &two(rise).2[42..],
        [48.2833, 44.94, 44.4229, 43.9695, 43.3223, 42.8005, 42.5396]
    );
    assert_eq!(
        two(fall).2[..7],
        [8.6958, 9.36893, 9.38317, 9.32154, 9.20703, 8.91653, 8.41436]
    );
    assert_eq!(two(fall).2[48], 43.4425);

    // On the grid, and between four points by the bilinear formula: rows 2
    // and 3 of the rise table, at slews 174 and 329.4 ps, and columns 2 and
    // 3, at loads 39 and 64.8 fF.
    assert_eq!(rise.eval(18.6, 1.0), 8.83352);
    assert_eq!(rise.eval(2507.4, 300.0), 42.5396);
    let values = &two(rise).2;
    let (slew, load) = (250.0, 50.0);
    let along_slew = (slew - 174.0) / (329.4 - 174.0);
    let along_load = (load - 39.0) / (64.8 - 39.0);
    let at_low_load = values[2 * 7 + 2] + along_slew * (values[3 * 7 + 2] - values[2 * 7 + 2]);
    let at_high_load = values[2 * 7 + 3] + along_slew * (values[3 * 7 + 3] - values[2 * 7 + 3]);
    let expected = at_low_load + along_load * (at_high_load - at_low_load);
    let got = rise.eval(slew, load);
    let rel_err = (got - expected).abs() / expected.abs();
    assert!(
        rel_err < 1e-9,
        "got {got}, want {expected} (rel err {rel_err:e})"
    );
    assert_eq!(fall.eval(18.6, 1.0), 8.6958);
    Ok(())
}

#[test]
fn a_library_without_power_groups_reads_none() -> R<()> {
    let library = load(&fixture(ALTERNATE)?)?;
    assert!(library.power_templates.is_empty());
    assert!(library.power_template("scalar").is_none());
    for cell in &library.cells {
        assert_eq!(cell.cell_leakage_power, None, "{}", cell.name);
        assert!(cell.leakage_power.is_empty(), "{}", cell.name);
        for pin in &cell.pins {
            assert!(pin.internal_power.is_empty(), "{}/{}", cell.name, pin.name);
        }
    }

    let empty = load(&library_with(UNITS, ""))?;
    assert!(empty.power_templates.is_empty());
    assert!(empty.cells.is_empty());
    Ok(())
}

#[test]
fn power_tables_reject_third_axes_at_the_declaration() -> R<()> {
    let values = r#"values ("10,20", "30,40");"#;
    let table = powered_pin(&format!("rise_power (grid) {{ {values} }}"));
    let axes = r#"variable_1 : input_transition_time;
        variable_2 : total_output_net_capacitance;
        index_1 ("0,1");
        index_2 ("0,1");"#;
    let variable = "variable_3 : equal_or_opposite_output_net_capacitance;";
    for kind in ["power_lut_template", "lu_table_template"] {
        for (third, location) in [
            (format!(r#"{variable} index_3 ("0,1");"#), variable),
            (format!(r#"{variable} index_3 ("0");"#), variable),
            (r#"index_3 ("0");"#.to_owned(), r#"index_3 ("0");"#),
        ] {
            let src = library(&format!(
                "{kind} (grid) {{ {axes} {third} }} cell (c) {{ {table} }}"
            ));
            let err = load(&src).expect_err("a power table cannot use a third axis");
            assert_eq!(
                err,
                LibertyError::ThirdPowerAxis {
                    span: span_of(&src, location, 0)?
                }
            );
        }
    }

    let index = r#"index_3 ("0");"#;
    let src = powered(&format!("fall_power (slew_load) {{ {index} {values} }}"));
    let err = load(&src).expect_err("a table override cannot introduce a third axis");
    assert_eq!(
        err,
        LibertyError::ThirdPowerAxis {
            span: span_of(&src, index, 0)?
        }
    );
    Ok(())
}

#[test]
fn scalar_power_tables_validate_explicit_indices() -> R<()> {
    let scalar = |index: &str| {
        powered(&format!(
            r#"rise_power (scalar) {{ {index} values ("0.042"); }}"#
        ))
    };
    for index in ["", r#"index_1 ("0");"#] {
        let library = load(&scalar(index))?;
        let group = power(pin_of(cell_of(&library, "c")?, "A")?, 0)?;
        assert_eq!(group.rise_power, Some(PowerTable::Scalar(42.0)));
    }
    for index in [
        r#"index_1 ("0,1");"#,
        r#"index_1 ("");"#,
        r#"index_2 ("0");"#,
        r#"index_3 ("0");"#,
    ] {
        let src = scalar(index);
        let err = load(&src).expect_err("invalid index on a scalar power table");
        assert_eq!(err.span(), span_of(&src, index, 0)?);
    }
    let src = scalar(r#"index_1 ("NaN");"#);
    assert_eq!(
        load(&src).unwrap_err(),
        LibertyError::InvalidNumber {
            text: "NaN".to_owned(),
            span: span_of(&src, "NaN", 0)?,
        }
    );
    Ok(())
}

#[test]
fn power_errors_carry_the_span_of_the_offending_statement() {
    type Expected = fn(&str) -> R<LibertyError>;

    // A library with `POWER_GRID` and one cell whose pin `A` holds `body` in
    // its `internal_power` group.
    let grid = |body: &str| {
        library(&format!(
            "{POWER_GRID}  cell (c) {{\n{}}}",
            powered_pin(body)
        ))
    };
    let axes = "    variable_1 : input_transition_time;\n    index_1 ( \"0.010, 0.100\" );\n";

    let cases: Vec<(&str, String, Expected)> = vec![
        // Power templates.
        (
            "a power template without variable_1",
            library(&power_template("p", "    index_1 ( \"0.010, 0.100\" );\n")),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "power_lut_template",
                    attribute: "variable_1",
                    span: span_of(src, "power_lut_template", 0)?,
                })
            },
        ),
        (
            "a power template without index_1",
            library(&power_template(
                "p",
                "    variable_1 : input_transition_time;\n",
            )),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "power_lut_template",
                    attribute: "index_1",
                    span: span_of(src, "power_lut_template", 0)?,
                })
            },
        ),
        (
            "a power template with variable_2 but no index_2",
            library(&power_template(
                "p",
                "    variable_1 : input_transition_time;\n    variable_2 : total_output_net_capacitance;\n    index_1 ( \"0.010, 0.100\" );\n",
            )),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "power_lut_template",
                    attribute: "index_2",
                    span: span_of(src, "power_lut_template", 0)?,
                })
            },
        ),
        (
            "a power template with index_2 but no variable_2",
            library(&power_template(
                "p",
                "    variable_1 : input_transition_time;\n    index_1 ( \"0.010, 0.100\" );\n    index_2 ( \"0.010, 0.200\" );\n",
            )),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "power_lut_template",
                    attribute: "variable_2",
                    span: span_of(src, "power_lut_template", 0)?,
                })
            },
        ),
        (
            "a power template with an unknown variable",
            library(&power_template(
                "p",
                "    variable_1 : input_slew;\n    index_1 ( \"0.010, 0.100\" );\n",
            )),
            |src| {
                Ok(LibertyError::UnknownVariable {
                    text: "input_slew".to_owned(),
                    span: span_of(src, "input_slew", 0)?,
                })
            },
        ),
        (
            "a power template with a bad axis number",
            library(&power_template(
                "p",
                "    variable_1 : input_transition_time;\n    index_1 ( \"0.010, 0.0x1\" );\n",
            )),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "0.0x1".to_owned(),
                    span: span_of(src, "0.0x1", 0)?,
                })
            },
        ),
        (
            "two power templates with one name",
            library(&format!("{}{}", power_template("p", axes), power_template("p", axes))),
            |src| {
                Ok(LibertyError::DuplicateName {
                    group: "power_lut_template",
                    name: "p".to_owned(),
                    span: span_of(src, "power_lut_template", 1)?,
                })
            },
        ),
        (
            "a power template without a name",
            library("  power_lut_template () {\n    variable_1 : input_transition_time;\n    index_1 ( \"0.010\" );\n  }\n"),
            |src| {
                Ok(LibertyError::GroupName {
                    group: "power_lut_template",
                    span: span_of(src, "power_lut_template", 0)?,
                })
            },
        ),
        // Power tables.
        (
            "a power table that refers to no defined template",
            grid("        rise_power (nope) {\n          values ( \"0.0017\" );\n        }\n"),
            |src| {
                Ok(LibertyError::MissingTemplate {
                    table: "rise_power",
                    template: "nope".to_owned(),
                    span: span_of(src, "nope", 0)?,
                })
            },
        ),
        (
            "a power table with neither a template nor a namesake",
            grid("        rise_power () {\n          values ( \"0.0017\" );\n        }\n"),
            |src| {
                Ok(LibertyError::MissingTemplate {
                    table: "rise_power",
                    template: "rise_power".to_owned(),
                    span: span_of(src, "rise_power", 0)?,
                })
            },
        ),
        (
            "a timing table that names a power template",
            library(&format!(
                "{}  cell (c) {{\n    pin (A) {{\n      direction : output;\n      timing () {{\n        related_pin : \"A\";\n        cell_rise (pw) {{\n{VALUES}        }}\n      }}\n    }}\n  }}\n",
                power_template("pw", axes)
            )),
            |src| {
                Ok(LibertyError::MissingTemplate {
                    table: "cell_rise",
                    template: "pw".to_owned(),
                    span: span_of(src, "pw", 1)?,
                })
            },
        ),
        (
            "a power table whose template has no second variable",
            library(&format!(
                "{POWER_SLEW}  cell (c) {{\n{}}}",
                powered_pin(
                    "        rise_power (slew) {\n          index_2 ( \"0.010, 0.200\" );\n          values ( \"0.0011, 0.0019\" );\n        }\n"
                )
            )),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "power_lut_template",
                    attribute: "variable_2",
                    span: span_of(src, "slew", 1)?,
                })
            },
        ),
        (
            "a power table named after two templates",
            grid("        rise_power (slew_load, slew_load) {\n          values ( \"0.0011, 0.0019\" );\n        }\n"),
            |src| {
                Ok(LibertyError::GroupName {
                    group: "rise_power",
                    span: span_of(src, "rise_power", 0)?,
                })
            },
        ),
        (
            "too few values for the axes of a power table",
            grid("        rise_power (slew_load) {\n          values ( \"0.0011, 0.0019\" );\n        }\n"),
            |src| {
                Ok(LibertyError::ValueCount {
                    expected: 4,
                    found: 2,
                    span: span_of(src, "values ( \"0.0011, 0.0019\" );", 0)?,
                })
            },
        ),
        (
            "too many values for the axes of a power table",
            grid("        rise_power (slew_load) {\n          values ( \"0.0011, 0.0019\", \"0.0012, 0.0020\", \"0.0012, 0.0020\" );\n        }\n"),
            |src| {
                Ok(LibertyError::ValueCount {
                    expected: 4,
                    found: 6,
                    span: span_of(src, "values ( \"0.0011, 0.0019\", \"0.0012, 0.0020\", \"0.0012, 0.0020\" );", 0)?,
                })
            },
        ),
        (
            "a power table without values",
            grid("        rise_power (slew_load) {\n          index_1 ( \"0.010, 0.100\" );\n        }\n"),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "rise_power",
                    attribute: "values",
                    span: span_of(src, "rise_power", 0)?,
                })
            },
        ),
        (
            "a power table value that is not a number",
            grid("        rise_power (slew_load) {\n          values ( \"0.0011, 0.0x1\", \"0.0012, 0.0020\" );\n        }\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "0.0x1".to_owned(),
                    span: span_of(src, "0.0x1", 0)?,
                })
            },
        ),
        (
            "a power table value that is not finite",
            grid("        rise_power (slew_load) {\n          values ( \"0.0011\", NaN, \"0.0012, 0.0020\" );\n        }\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "NaN".to_owned(),
                    span: span_of(src, "NaN", 0)?,
                })
            },
        ),
        (
            "a power table value that overflows its unit",
            grid("        rise_power (slew_load) {\n          values ( \"1e308\", \"1e308\", \"1e308\", \"1e308\" );\n        }\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "1e308".to_owned(),
                    span: span_of(src, "1e308", 0)?,
                })
            },
        ),
        (
            "a power table with an axis that does not run one way",
            grid("        rise_power (slew_load) {\n          index_1 ( \"0.010, 0.100, 0.050\" );\n          values ( \"0.0011, 0.0019\", \"0.0012, 0.0020\", \"0.0012, 0.0020\" );\n        }\n"),
            |src| {
                Ok(LibertyError::InvalidTable {
                    table: "rise_power",
                    source: NldmError::NonIncreasingAxis { axis: 1, index: 2 },
                    span: span_of(src, "rise_power", 0)?,
                })
            },
        ),
        (
            "the same power table twice in one group",
            grid("        rise_power (slew_load) {\n          values ( \"0.0011, 0.0019\", \"0.0012, 0.0020\" );\n        }\n        rise_power (slew_load) {\n          values ( \"0.0011, 0.0019\", \"0.0012, 0.0020\" );\n        }\n"),
            |src| {
                Ok(LibertyError::DuplicateName {
                    group: "internal_power",
                    name: "rise_power".to_owned(),
                    span: span_of(src, "rise_power", 1)?,
                })
            },
        ),
        // Scalar tables.
        (
            "a scalar table with two values",
            grid("        power (scalar) {\n          values ( \"0.0011, 0.0019\" );\n        }\n"),
            |src| {
                Ok(LibertyError::ValueCount {
                    expected: 1,
                    found: 2,
                    span: span_of(src, "values ( \"0.0011, 0.0019\" );", 0)?,
                })
            },
        ),
        (
            "a scalar table without values",
            grid("        fall_power (scalar) {\n        }\n"),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "fall_power",
                    attribute: "values",
                    span: span_of(src, "fall_power", 0)?,
                })
            },
        ),
        (
            "a scalar table whose value is not finite",
            grid("        power (scalar) {\n          values ( NaN );\n        }\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "NaN".to_owned(),
                    span: span_of(src, "NaN", 0)?,
                })
            },
        ),
        // Internal power groups.
        (
            "several related pins in an internal_power group",
            pin("      direction : output;\n      internal_power () {\n        related_pin ( \"A\", \"B\" );\n      }\n"),
            |src| {
                Ok(LibertyError::AttributeForm {
                    attribute: "related_pin",
                    span: span_of(src, "related_pin ( \"A\", \"B\" );", 0)?,
                })
            },
        ),
        (
            "a `when` of an internal_power group written as a list",
            pin("      direction : output;\n      internal_power () {\n        when ( \"!A\" );\n      }\n"),
            |src| {
                Ok(LibertyError::AttributeForm {
                    attribute: "when",
                    span: span_of(src, "when ( \"!A\" );", 0)?,
                })
            },
        ),
        // Leakage.
        (
            "a leakage_power group without value",
            cell("    leakage_power () {\n      when : \"A\";\n    }\n"),
            |src| {
                // The unit attribute `leakage_power_unit` comes first.
                Ok(LibertyError::MissingAttribute {
                    group: "leakage_power",
                    attribute: "value",
                    span: span_of(src, "leakage_power", 1)?,
                })
            },
        ),
        (
            "a leakage value that is not finite",
            cell("    leakage_power () {\n      value : NaN;\n    }\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "NaN".to_owned(),
                    span: span_of(src, "NaN", 0)?,
                })
            },
        ),
        (
            "a leakage value given twice",
            cell("    leakage_power () {\n      value : 0.1;\n      value : 0.2;\n    }\n"),
            |src| {
                Ok(LibertyError::DuplicateAttribute {
                    attribute: "value",
                    span: span_of(src, "value : 0.2;", 0)?,
                })
            },
        ),
        (
            "a cell leakage that is not finite",
            cell("    cell_leakage_power : inf;\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "inf".to_owned(),
                    span: span_of(src, "inf", 0)?,
                })
            },
        ),
        (
            "a cell leakage in group form",
            cell("    cell_leakage_power ( 0.2 );\n"),
            |src| {
                Ok(LibertyError::AttributeForm {
                    attribute: "cell_leakage_power",
                    span: span_of(src, "cell_leakage_power ( 0.2 );", 0)?,
                })
            },
        ),
    ];

    let mut seen = std::collections::BTreeSet::new();
    for (name, src, expected) in &cases {
        assert!(seen.insert(*name), "two cases named {name:?}");
        let got = load(src).err();
        let wanted = expected(src);
        match wanted {
            Ok(expected) => assert_eq!(got, Some(expected), "{name}:\n{src}"),
            Err(why) => {
                panic!("{name}: its expected error is not well-formed ({why}); got {got:?}\n{src}")
            }
        }
    }
    assert_eq!(cases.len(), 31, "every case above ran");
}

#[test]
fn a_missing_power_template_names_both_template_groups() -> R<()> {
    let src = library(&format!(
        "  cell (c) {{\n{}}}",
        powered_pin("        rise_power (nope) {\n          values ( \"0.0017\" );\n        }\n")
    ));
    let error = load(&src).expect_err("no template `nope`");
    assert_eq!(
        error.to_string(),
        format!(
            "{}: {}",
            span_of(&src, "nope", 0)?.start,
            "no power_lut_template or lu_table_template named \"nope\", referenced by rise_power"
        )
    );
    assert_eq!(error.span(), span_of(&src, "nope", 0)?);
    Ok(())
}

// ---------------------------------------------------------------------------
// What the SKY130 HD libraries state and this reader used to reject: a
// `normalized_voltage` axis, four `timing_type` values, and scalar timing
// tables. Each library below is written here by hand; no PDK file is read.
// ---------------------------------------------------------------------------

#[test]
fn a_normalized_voltage_axis_is_scaled_by_no_library_unit() -> R<()> {
    // Every unit but the volt is far from its canonical one, so that an
    // axis scaled by the wrong one would show.
    let units = "  time_unit : \"1ns\";\n  capacitive_load_unit (1, pf);\n  voltage_unit : \"1mV\";\n  current_unit : \"1uA\";\n  pulling_resistance_unit (1, kohm);\n  leakage_power_unit : \"nW\";\n";
    let src = library_with(
        units,
        &format!(
            "{}\n  cell (c) {{\n    pin (A) {{\n      direction : output;\n      timing () {{\n        related_pin : \"B\";\n        cell_rise (driver_waveform_template) {{\n          index_1 ( \"0.020, 0.200\" );\n          index_2 ( \"0.25, 0.75\" );\n          values ( \"0.1, 0.2\", \"0.3, 0.4\" );\n        }}\n      }}\n    }}\n    pin (B) {{ direction : input; }}\n  }}\n",
            "  lu_table_template (driver_waveform_template) {\n    variable_1 : input_net_transition;\n    variable_2 : normalized_voltage;\n    index_1 ( \"0.010, 0.100\" );\n    index_2 ( \"0.0, 0.5, 1.0\" );\n  }\n"
        ),
    );
    let library = load(&src)?;
    let template = library
        .template("driver_waveform_template")
        .ok_or("no driver_waveform_template")?;
    assert_eq!(template.variable_1, Variable::InputNetTransition);
    assert_eq!(template.variable_2, Some(Variable::NormalizedVoltage));
    // The transition axis is in nanoseconds; the voltage axis is a plain
    // fraction of the supply, whatever the `voltage_unit`.
    assert_eq!(template.index_1, [10.0, 100.0]);
    assert_eq!(
        template.index_2.as_deref(),
        Some([0.0, 0.5, 1.0].as_slice())
    );
    assert_eq!(
        Variable::NormalizedVoltage.quantity(),
        Quantity::Dimensionless
    );
    assert_eq!(
        library
            .units
            .scale(Variable::NormalizedVoltage.quantity())
            .factor(),
        1.0
    );

    // A table over that template scales its overridden axes the same way.
    let cell = cell_of(&library, "c")?;
    let rise = table(&arc(pin_of(cell, "A")?, 0)?.cell_rise, "cell_rise")?;
    assert_eq!(rise.variable_1(), Some(Variable::InputNetTransition));
    assert_eq!(rise.variable_2(), Some(Variable::NormalizedVoltage));
    assert_eq!(
        two(rise),
        (
            [20.0, 200.0].as_slice(),
            [0.25, 0.75].as_slice(),
            [100.0, 200.0, 300.0, 400.0].as_slice()
        )
    );
    Ok(())
}

#[test]
fn the_timing_types_of_sky130_flip_flops_and_three_state_cells_are_read() -> R<()> {
    for (name, timing_type) in [
        ("min_pulse_width", TimingType::MinPulseWidth),
        ("non_seq_setup_rising", TimingType::NonSeqSetupRising),
        ("non_seq_hold_rising", TimingType::NonSeqHoldRising),
        ("three_state_enable", TimingType::ThreeStateEnable),
        // Accepted before; kept here so the five load alike.
        ("three_state_disable", TimingType::ThreeStateDisable),
    ] {
        let src = timing(&format!(
            "        timing_type : \"{name}\";\n        rise_constraint (t) {{\n          values ( \"0.0213, 0.0388\" );\n        }}\n"
        ));
        let library = load(&src)?;
        assert_eq!(TimingType::from_name(name), Some(timing_type), "{name}");
        let arc = arc(pin_of(cell_of(&library, "c")?, "A")?, 0)?;
        assert_eq!(arc.timing_type, Some(timing_type), "{name}");
        // The arc keeps its table, read as any other.
        let constraint = table(&arc.rise_constraint, "rise_constraint")?;
        assert_eq!(
            one(constraint),
            ([10.0, 100.0].as_slice(), [21.3, 38.8].as_slice()),
            "{name}"
        );
        assert_eq!(constraint.eval(100.0, 0.0), 38.8, "{name}");
    }
    Ok(())
}

#[test]
fn a_scalar_timing_table_evaluates_to_its_one_value_whatever_the_inputs() -> R<()> {
    // 0.0213, 0.0388, 0.0100, 0.0110, 0.0120 and 0.0130 ns of a 1 ns
    // library, each in the picoseconds every other table is read in.
    let src = timing(concat!(
        "        cell_rise (scalar) { values ( \"0.0213\" ); }\n",
        "        cell_fall (\"scalar\") { values ( \"0.0388\" ); }\n",
        "        rise_transition (scalar) { index_1 ( \"0\" ); values ( \"0.0100\" ); }\n",
        "        fall_transition (scalar) { values ( \"0.0110\" ); }\n",
        "        rise_constraint (scalar) { values ( \"0.0120\" ); }\n",
        "        fall_constraint (scalar) { values ( \"0.0130\" ); }\n",
    ));
    let library = load(&src)?;
    let arc = arc(pin_of(cell_of(&library, "c")?, "A")?, 0)?;
    for (slot, name, value) in [
        (&arc.cell_rise, "cell_rise", 21.3),
        (&arc.cell_fall, "cell_fall", 38.8),
        (&arc.rise_transition, "rise_transition", 10.0),
        (&arc.fall_transition, "fall_transition", 11.0),
        (&arc.rise_constraint, "rise_constraint", 12.0),
        (&arc.fall_constraint, "fall_constraint", 13.0),
    ] {
        let table = table(slot, name)?;
        let no_axis: &[f64] = &[];
        assert_eq!(table, &Table::Scalar(value), "{name}");
        assert_eq!(table.variable_1(), None, "{name}");
        assert_eq!(table.variable_2(), None, "{name}");
        assert_eq!(
            (table.axis1(), table.axis2(), table.values()),
            (no_axis, None, [value].as_slice()),
            "{name}"
        );
        for (x, y) in [(0.0, 0.0), (-5.0, 1e9), (7.0, 2.0)] {
            assert_eq!(table.eval(x, y), value, "{name} at ({x}, {y})");
        }
    }
    Ok(())
}

#[test]
fn a_scalar_timing_table_needs_exactly_one_value_and_a_single_point_index() -> R<()> {
    type Expected = fn(&str) -> R<LibertyError>;

    let cases: Vec<(&str, String, Expected)> = vec![
        (
            "a scalar timing table with two values",
            timing("        cell_rise (scalar) { values ( \"0.0213, 0.0388\" ); }\n"),
            |src| {
                Ok(LibertyError::ValueCount {
                    expected: 1,
                    found: 2,
                    span: span_of(src, "values ( \"0.0213, 0.0388\" );", 0)?,
                })
            },
        ),
        (
            "a scalar timing table with no value",
            timing("        rise_transition (scalar) { values (); }\n"),
            |src| {
                Ok(LibertyError::ValueCount {
                    expected: 1,
                    found: 0,
                    span: span_of(src, "values ();", 0)?,
                })
            },
        ),
        (
            "a scalar timing table with a two-point index",
            timing("        fall_transition (scalar) { index_1 ( \"0, 1\" ); values ( \"0.010\" ); }\n"),
            |src| Ok(LibertyError::ScalarIndex {
                span: span_of(src, "index_1 ( \"0, 1\" );", 0)?,
            }),
        ),
        (
            "a scalar timing table with a second index",
            timing("        cell_fall (scalar) { index_2 ( \"0\" ); values ( \"0.010\" ); }\n"),
            |src| Ok(LibertyError::ScalarIndex {
                span: span_of(src, "index_2 ( \"0\" );", 0)?,
            }),
        ),
        (
            "a scalar timing table with a third index",
            timing("        rise_transition (scalar) { index_3 ( \"0, 1\" ); values ( \"2\" ); }\n"),
            |src| Ok(LibertyError::ScalarIndex {
                span: span_of(src, "index_3 ( \"0, 1\" );", 0)?,
            }),
        ),
        (
            "a scalar timing table without values",
            timing("        rise_constraint (scalar) {\n        }\n"),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "rise_constraint",
                    attribute: "values",
                    span: span_of(src, "rise_constraint", 0)?,
                })
            },
        ),
        (
            "a scalar timing table whose value is not finite",
            timing("        fall_constraint (scalar) { values ( NaN ); }\n"),
            |src| {
                Ok(LibertyError::InvalidNumber {
                    text: "NaN".to_owned(),
                    span: span_of(src, "NaN", 0)?,
                })
            },
        ),
    ];

    for (name, src, expected) in &cases {
        let got = load(src).err();
        match expected(src) {
            Ok(expected) => assert_eq!(got, Some(expected), "{name}:\n{src}"),
            Err(why) => {
                panic!("{name}: its expected error is not well-formed ({why}); got {got:?}\n{src}")
            }
        }
    }
    assert_eq!(cases.len(), 7, "every case above ran");

    let src =
        &timing("        cell_rise (scalar) { index_1 ( \"0, 1\" ); values ( \"0.010\" ); }\n");
    let error = load(src).expect_err("a two-point index on a scalar table");
    assert_eq!(
        error.to_string(),
        format!(
            "{}: {}",
            span_of(src, "index_1 ( \"0, 1\" );", 0)?.start,
            "a scalar table allows only an optional index_1 with one point"
        )
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Boolean expressions: pin functions and the `ff` and `latch` groups.
// ---------------------------------------------------------------------------

const STDCELLS: &str = "../fixtures/chronos_test_stdcells.lib";

/// The span of the `range` of the unquoted text of the `n`th occurrence of
/// the quoted `string`, such as `"A B"` in `function : "A B";`.
fn quoted(src: &str, string: &str, n: usize, range: Range<usize>) -> R<Span> {
    let start = offset_of(src, string, n)? + 1;
    Ok(Span::new(
        pos_at(src, start + range.start),
        pos_at(src, start + range.end),
    ))
}

fn parse_error(span: Span, message: &str) -> ParseError {
    ParseError {
        message: message.to_owned(),
        span,
    }
}

/// The value of `expr` for every assignment to `names`, against `expected`.
fn truth_table(expr: &Expr, names: &[&str], expected: impl Fn(&[bool]) -> bool) {
    for bits in 0..1usize << names.len() {
        let values: Vec<bool> = (0..names.len())
            .map(|bit| ((bits >> bit) & 1) == 1)
            .collect();
        let value = expr.eval(&|name| {
            names
                .iter()
                .position(|known| *known == name)
                .map(|bit| values[bit])
        });
        assert_eq!(
            value,
            expected(&values),
            "{expr:?} with {names:?} at {values:?}"
        );
    }
}

/// The function of `pin`, which it must have.
fn function(pin: &Pin) -> R<&Expr> {
    pin.function
        .as_ref()
        .ok_or_else(|| format!("pin {} has no function", pin.name).into())
}

/// The `ff` group of `cell`, which it must have.
fn flip_flop(cell: &chronos::liberty::Cell) -> R<&chronos::liberty::FlipFlop> {
    cell.ff
        .as_ref()
        .ok_or_else(|| format!("cell {} has no ff group", cell.name).into())
}

/// The names of the two state variables of `group`.
fn states(group: &chronos::liberty::FlipFlop) -> (&str, &str) {
    (group.variable1.as_str(), group.variable2.as_str())
}

/// A library whose one cell has an input pin for each of `inputs`, the
/// sequential groups `groups`, and an output pin for each of `outputs`.
fn sequential_cell(inputs: &[&str], groups: &str, outputs: &[(&str, &str)]) -> String {
    let mut body = String::new();
    for name in inputs {
        body.push_str(&format!("    pin ({name}) {{ direction : input; }}\n"));
    }
    body.push_str(groups);
    for (name, function) in outputs {
        body.push_str(&format!(
            "    pin ({name}) {{ direction : output; function : \"{function}\"; }}\n"
        ));
    }
    cell(&body)
}

/// An `ff` group with the state variables `args` and the attributes `items`.
fn ff(args: &str, items: &str) -> String {
    format!("    ff ({args}) {{\n{items}    }}\n")
}

/// A `latch` group with the state variables `args` and the attributes `items`.
fn latch(args: &str, items: &str) -> String {
    format!("    latch ({args}) {{\n{items}    }}\n")
}

fn var(name: &str) -> Expr {
    Expr::Var(name.to_owned())
}

#[test]
fn the_stdcells_fixture_reads_its_functions_and_its_ff_group() -> R<()> {
    let src = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(STDCELLS))?;
    let library = load(&src)?;
    let names: Vec<_> = library
        .cells
        .iter()
        .map(|cell| cell.name.as_str())
        .collect();
    assert_eq!(names, ["INV", "BUF", "NAND2", "MUX2", "DFF", "DFFRN"]);

    // Every output has the function it was written with; an input has none.
    let inv = cell_of(&library, "INV")?;
    assert_eq!(pin_of(inv, "ZN")?.function, Some(Expr::parse("A'")?));
    assert_eq!(pin_of(inv, "A")?.function, None);
    assert_eq!(
        pin_of(cell_of(&library, "BUF")?, "Z")?.function,
        Some(Expr::parse("A")?)
    );
    let nand = cell_of(&library, "NAND2")?;
    assert_eq!(pin_of(nand, "ZN")?.function, Some(Expr::parse("(A B)'")?));
    assert_eq!(pin_of(nand, "ZN")?.function, Some(Expr::parse("!(A & B)")?));
    let mux = cell_of(&library, "MUX2")?;
    assert_eq!(
        pin_of(mux, "Z")?.function,
        Some(Expr::parse("(A S') + (B S)")?)
    );

    // The truth tables, by `eval`.
    truth_table(function(pin_of(inv, "ZN")?)?, &["A"], |v| !v[0]);
    truth_table(function(pin_of(nand, "ZN")?)?, &["A", "B"], |v| {
        !(v[0] & v[1])
    });
    // Z = (A & S') | (B & S): S low passes A, S high passes B.
    truth_table(function(pin_of(mux, "Z")?)?, &["A", "B", "S"], |v| {
        if v[2] {
            v[1]
        } else {
            v[0]
        }
    });

    // The flip-flop: its two state variables, its clock and its next state,
    // and no clear, preset or value for both active.
    let dff = cell_of(&library, "DFF")?;
    let group = flip_flop(dff)?;
    assert_eq!(states(group), ("IQ", "IQN"));
    assert_eq!(group.clocked_on, Expr::parse("CK")?);
    assert_eq!(group.next_state, Expr::parse("D")?);
    assert_eq!((&group.clear, &group.preset), (&None, &None));
    assert_eq!(
        (group.clear_preset_var1, group.clear_preset_var2),
        (None, None)
    );
    assert!(dff.latches.is_empty());
    // The output is the first state variable, which a supplied state decides.
    let q = function(pin_of(dff, "Q")?)?;
    assert_eq!(q, &Expr::parse("IQ")?);
    assert!(q.eval(&|name| (name == "IQ").then_some(true)));
    assert!(!q.eval(&|_| Some(false)));
    assert_eq!(pin_of(dff, "CK")?.function, None);
    assert_eq!(pin_of(dff, "D")?.function, None);

    // The flip-flop with the asynchronous reset: the same state variables,
    // clock and next state, and RN as its clear, of no preset.
    let dffrn = cell_of(&library, "DFFRN")?;
    let group = flip_flop(dffrn)?;
    assert_eq!(states(group), ("IQ", "IQN"));
    assert_eq!(group.clocked_on, Expr::parse("CK")?);
    assert_eq!(group.next_state, Expr::parse("D")?);
    assert_eq!(group.clear, Some(Expr::parse("RN'")?));
    assert_eq!(group.preset, None);
    assert_eq!(function(pin_of(dffrn, "Q")?)?, &Expr::parse("IQ")?);
    assert!(dffrn.latches.is_empty());

    // A combinational cell has no sequential group.
    for name in ["INV", "BUF", "NAND2", "MUX2"] {
        let cell = cell_of(&library, name)?;
        assert_eq!(cell.ff, None, "{name}");
        assert!(cell.latches.is_empty(), "{name}");
    }
    Ok(())
}

/// A library whose only cell is empty, with `items` before it.
fn bare(items: &str) -> String {
    library(&format!(
        "{items}  cell (c) {{\n    pin (A) {{ direction : input; }}\n  }}\n"
    ))
}

#[test]
fn slew_thresholds_are_read_under_their_names_and_default_otherwise() -> R<()> {
    // Liberty Reference Manual R-2020.09, ch. 2, "library Group": the four
    // thresholds default to 10, 90, 90 and 10 %, and the derate to 1.0. The
    // lower threshold of a falling edge is the one the edge starts from.
    let defaults = SlewThresholds {
        lower_rise: 10.0,
        upper_rise: 90.0,
        lower_fall: 90.0,
        upper_fall: 10.0,
        derate: 1.0,
    };
    assert_eq!(SlewThresholds::default(), defaults);
    assert_eq!(load(&bare(""))?.slew_thresholds, defaults);

    let stated = SlewThresholds {
        lower_rise: 20.0,
        upper_rise: 80.0,
        lower_fall: 70.0,
        upper_fall: 30.0,
        derate: 0.6,
    };
    let src = bare(
        "  slew_lower_threshold_pct_rise : 20;\n  slew_upper_threshold_pct_rise : 80.0;\n  \
         slew_lower_threshold_pct_fall : 70.0;\n  slew_upper_threshold_pct_fall : 30;\n  \
         slew_derate_from_library : 0.6;\n",
    );
    assert_eq!(load(&src)?.slew_thresholds, stated);

    // Each attribute stands on its own, beside the defaults of the others.
    for (line, expected) in [
        (
            "  slew_lower_threshold_pct_rise : 5.0;\n",
            SlewThresholds {
                lower_rise: 5.0,
                ..defaults
            },
        ),
        (
            "  slew_upper_threshold_pct_rise : 95;\n",
            SlewThresholds {
                upper_rise: 95.0,
                ..defaults
            },
        ),
        (
            "  slew_lower_threshold_pct_fall : 95;\n",
            SlewThresholds {
                lower_fall: 95.0,
                ..defaults
            },
        ),
        (
            "  slew_upper_threshold_pct_fall : 5.0;\n",
            SlewThresholds {
                upper_fall: 5.0,
                ..defaults
            },
        ),
        (
            "  slew_derate_from_library : 0.5;\n",
            SlewThresholds {
                derate: 0.5,
                ..defaults
            },
        ),
    ] {
        assert_eq!(load(&bare(line))?.slew_thresholds, expected, "{line}");
    }

    // The delay thresholds are not among them.
    assert_eq!(
        load(&bare(
            "  input_threshold_pct_rise : 40;\n  output_threshold_pct_fall : 60;\n"
        ))?
        .slew_thresholds,
        defaults
    );

    // The shared fixture library and the IHP excerpt measure between 20 % and
    // 80 % on both edges, the lower voltage named first on each, and state a
    // derate of 1.
    let src = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(STDCELLS))?;
    let twenty_eighty = SlewThresholds {
        lower_rise: 20.0,
        upper_rise: 80.0,
        lower_fall: 20.0,
        upper_fall: 80.0,
        derate: 1.0,
    };
    assert_eq!(load(&src)?.slew_thresholds, twenty_eighty);
    assert_eq!(load(&fixture(IHP_EXCERPT)?)?.slew_thresholds, twenty_eighty);
    Ok(())
}

#[test]
fn slew_attributes_outside_their_range_are_errors_at_their_value() -> R<()> {
    // A threshold strictly between 0 and 100 %, unlike its pair; a derate
    // that is positive.
    for (line, attribute, text) in [
        (
            "slew_lower_threshold_pct_rise : 0;",
            "slew_lower_threshold_pct_rise",
            "0",
        ),
        (
            "slew_lower_threshold_pct_rise : 100.0;",
            "slew_lower_threshold_pct_rise",
            "100.0",
        ),
        (
            "slew_upper_threshold_pct_rise : -5;",
            "slew_upper_threshold_pct_rise",
            "-5",
        ),
        (
            "slew_lower_threshold_pct_fall : 120;",
            "slew_lower_threshold_pct_fall",
            "120",
        ),
        (
            "slew_upper_threshold_pct_fall : 1e2;",
            "slew_upper_threshold_pct_fall",
            "1e2",
        ),
        // Equal to the default lower threshold of a rising edge.
        (
            "slew_upper_threshold_pct_rise : 10;",
            "slew_upper_threshold_pct_rise",
            "10",
        ),
        // Equal to the default upper threshold of a falling edge.
        (
            "slew_lower_threshold_pct_fall : 10.0;",
            "slew_lower_threshold_pct_fall",
            "10.0",
        ),
        (
            "slew_derate_from_library : 0;",
            "slew_derate_from_library",
            "0",
        ),
        (
            "slew_derate_from_library : -1.0;",
            "slew_derate_from_library",
            "-1.0",
        ),
    ] {
        let src = bare(&format!("  {line}\n"));
        let start = offset_of(&src, line, 0)? + line.rfind(text).unwrap();
        let span = Span::new(pos_at(&src, start), pos_at(&src, start + text.len()));
        assert_eq!(
            load(&src),
            Err(LibertyError::InvalidSlew {
                attribute,
                text: text.to_owned(),
                span,
            }),
            "{line}"
        );
        assert_eq!(
            load(&src).unwrap_err().to_string(),
            format!(
                "{}:{}: {attribute} is {text}: a slew threshold lies strictly between 0 and 100 % \
                 and differs from the other threshold of its edge, and a slew derate is positive",
                span.start.line, span.start.col
            ),
            "{line}"
        );
    }

    // A stated pair that does not differ, both at fault.
    let src =
        bare("  slew_lower_threshold_pct_fall : 30;\n  slew_upper_threshold_pct_fall : 30;\n");
    assert_eq!(
        load(&src),
        Err(LibertyError::InvalidSlew {
            attribute: "slew_upper_threshold_pct_fall",
            text: "30".to_owned(),
            span: span_of(&src, "30", 1)?,
        })
    );
    // What is not a finite number is not a slew attribute either.
    for (line, text) in [
        ("slew_derate_from_library : x;", "x"),
        ("slew_derate_from_library : nan;", "nan"),
        ("slew_derate_from_library : inf;", "inf"),
        ("slew_lower_threshold_pct_rise : inf;", "inf"),
        ("slew_upper_threshold_pct_rise : 1e400;", "1e400"),
    ] {
        let src = bare(&format!("  {line}\n"));
        let start = offset_of(&src, line, 0)? + line.rfind(text).unwrap();
        assert_eq!(
            load(&src).unwrap_err(),
            LibertyError::InvalidNumber {
                text: text.to_owned(),
                span: Span::new(pos_at(&src, start), pos_at(&src, start + text.len())),
            },
            "{line}"
        );
    }
    // Given twice, and in the form of a list.
    let twice = bare("  slew_derate_from_library : 1;\n  slew_derate_from_library : 0.5;\n");
    assert_eq!(
        load(&twice).unwrap_err(),
        LibertyError::DuplicateAttribute {
            attribute: "slew_derate_from_library",
            span: span_of(&twice, "slew_derate_from_library : 0.5;", 0)?,
        }
    );
    let listed = bare("  slew_derate_from_library ( 0.5 );\n");
    assert_eq!(
        load(&listed).unwrap_err(),
        LibertyError::AttributeForm {
            attribute: "slew_derate_from_library",
            span: span_of(&listed, "slew_derate_from_library ( 0.5 );", 0)?,
        }
    );
    Ok(())
}

#[test]
fn the_typed_model_fixtures_read_their_ff_groups_and_functions() -> R<()> {
    // `dfr_1` clears through RN and clocks on CLK.
    let library = load(&fixture(SYNTHETIC)?)?;
    let dfr = cell_of(&library, "dfr_1")?;
    let group = flip_flop(dfr)?;
    assert_eq!(states(group), ("IQ", "IQN"));
    assert_eq!(group.clocked_on, Expr::parse("CLK")?);
    assert_eq!(group.next_state, Expr::parse("D")?);
    let clear = group.clear.as_ref().ok_or("no clear")?;
    assert_eq!(clear, &Expr::parse("!RN")?);
    assert_eq!(clear, &Expr::parse("RN'")?);
    assert!(clear.eval(&|name| Some(name != "RN")));
    assert!(!clear.eval(&|name| Some(name == "RN")));
    assert_eq!(
        (
            &group.preset,
            group.clear_preset_var1,
            group.clear_preset_var2
        ),
        (&None, None, None)
    );
    assert!(dfr.latches.is_empty());
    assert_eq!(pin_of(dfr, "Q")?.function, Some(Expr::parse("IQ")?));
    assert_eq!(pin_of(dfr, "RN")?.direction, Direction::Input);
    for name in ["inv_1", "nand2_1"] {
        assert_eq!(cell_of(&library, name)?.ff, None, "{name}");
        assert!(cell_of(&library, name)?.latches.is_empty(), "{name}");
    }
    assert_eq!(
        pin_of(cell_of(&library, "nand2_1")?, "Y")?.function,
        Some(Expr::parse("!(A&B)")?)
    );

    // `dff_1` of the alternate units clocks on CLK.
    let library = load(&fixture(ALTERNATE)?)?;
    let group = flip_flop(cell_of(&library, "dff_1")?)?;
    assert_eq!(group.clocked_on, Expr::parse("CLK")?);
    assert_eq!(group.next_state, Expr::parse("D")?);
    assert_eq!((&group.clear, &group.preset), (&None, &None));
    assert_eq!(
        pin_of(cell_of(&library, "buf_2")?, "Y")?.function,
        Some(Expr::parse("A")?)
    );
    assert_eq!(cell_of(&library, "buf_2")?.ff, None);

    // The IHP excerpt's output names its input; the excerpt has no sequential cell.
    let library = load(&fixture(IHP_EXCERPT)?)?;
    let buf = cell_of(&library, "sg13g2_buf_1")?;
    assert_eq!(pin_of(buf, "X")?.function, Some(Expr::parse("A")?));
    assert_eq!(pin_of(buf, "A")?.function, None);
    assert_eq!(buf.ff, None);
    assert!(buf.latches.is_empty());
    Ok(())
}

#[test]
fn escaped_quoted_pin_names_resolve_and_evaluate() -> R<()> {
    let src = sequential_cell(
        &[r#""1A""#, r#""bus[0]""#, r#""0""#],
        "",
        &[("Y", r#"\"1A\""#), ("Z", r#"\"0\" \"bus[0]\"'"#)],
    );
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    truth_table(function(pin_of(cell, "Y")?)?, &["1A"], |v| v[0]);
    truth_table(function(pin_of(cell, "Z")?)?, &["0", "bus[0]"], |v| {
        v[0] && !v[1]
    });

    Ok(())
}

#[test]
fn functions_read_through_the_model_follow_the_manual_s_precedence() -> R<()> {
    // A text, the same expression in another spelling, the names it uses, the
    // table it must give, and the table of a reading it must not give.
    type Equivalence = (
        &'static str,
        &'static str,
        &'static [&'static str],
        fn(&[bool]) -> bool,
        fn(&[bool]) -> bool,
    );
    let cases: Vec<Equivalence> = vec![
        (
            "A B + C",
            "(A&B)|C",
            &["A", "B", "C"],
            |v| v[0] & v[1] | v[2],
            |v| v[0] & (v[1] | v[2]),
        ),
        ("!A", "A'", &["A"], |v| !v[0], |v| v[0]),
        (
            "A^B",
            "A ^ B",
            &["A", "B"],
            |v| v[0] ^ v[1],
            |v| v[0] == v[1],
        ),
        // White space AND with parenthesised operands.
        (
            "(A B) (C D)",
            "(A&B)&(C&D)",
            &["A", "B", "C", "D"],
            |v| v[0] & v[1] & v[2] & v[3],
            |v| v[0] & v[1] | v[2] & v[3],
        ),
        (
            "(A + B) (C + D)",
            "(A|B)&(C|D)",
            &["A", "B", "C", "D"],
            |v| (v[0] | v[1]) & (v[2] | v[3]),
            |v| v[0] | v[1] & v[2] | v[3],
        ),
        // The manual binds XOR tighter than AND, unlike C.
        (
            "A ^ B & C",
            "(A ^ B) & C",
            &["A", "B", "C"],
            |v| (v[0] ^ v[1]) & v[2],
            |v| v[0] ^ (v[1] & v[2]),
        ),
        (
            "A & B | C ^ D",
            "(A&B)|(C^D)",
            &["A", "B", "C", "D"],
            |v| v[0] & v[1] | v[2] ^ v[3],
            |v| (v[0] & v[1] | v[2]) ^ v[3],
        ),
        (
            "A * B + C",
            "A & B | C",
            &["A", "B", "C"],
            |v| v[0] & v[1] | v[2],
            |v| v[0] & (v[1] | v[2]),
        ),
        (
            "A !B'",
            "A & !(B')",
            &["A", "B"],
            |v| v[0] & v[1],
            |v| v[0] & !v[1],
        ),
    ];
    for (text, same, names, expected, other) in cases {
        let src = sequential_cell(names, "", &[("Y", text), ("Z", same)]);
        let loaded = load(&src)?;
        let cell = cell_of(&loaded, "c")?;
        let (y, z) = (function(pin_of(cell, "Y")?)?, function(pin_of(cell, "Z")?)?);
        assert_eq!(y, z, "{text:?} and {same:?}");
        truth_table(y, names, expected);
        truth_table(z, names, expected);
        // The two readings differ, so the table above tells them apart.
        let differs = (0..1usize << names.len()).any(|bits| {
            let values: Vec<bool> = (0..names.len())
                .map(|bit| ((bits >> bit) & 1) == 1)
                .collect();
            expected(&values) != other(&values)
        });
        assert!(differs, "{text:?}: its two readings do not differ");
    }
    // The constants stay in the tree as written, and give the value of `A`.
    assert_eq!(
        Expr::parse("1 A")?,
        Expr::And(vec![Expr::Const(true), var("A")])
    );
    truth_table(&Expr::parse("1 A")?, &["A"], |v| v[0]);
    truth_table(&Expr::parse("0 + A")?, &["A"], |v| v[0]);
    let src = sequential_cell(&["A"], "", &[("Y", "1 A"), ("Z", "0 + A")]);
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    truth_table(function(pin_of(cell, "Y")?)?, &["A"], |v| v[0]);
    truth_table(function(pin_of(cell, "Z")?)?, &["A"], |v| v[0]);
    Ok(())
}

#[test]
fn latch_groups_read_their_state_enable_data_and_reset_data() -> R<()> {
    // A transparent latch with active-low clear and preset, its group written
    // before the pins it names (Liberty Reference Manual R-2020.09, ch. 2,
    // "latch Group").
    let src = sequential_cell(
        &["D", "GATE", "RN", "SN"],
        &latch(
            "IQ, IQN",
            concat!(
                "      clear : \"!RN\";\n",
                "      preset : \"!SN\";\n",
                "      clear_preset_var1 : L;\n",
                "      clear_preset_var2 : H;\n",
                "      enable : \"GATE\";\n",
                "      data_in : \"D\";\n",
            ),
        ),
        &[("Q", "IQ"), ("QN", "IQN")],
    );
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    assert_eq!(cell.ff, None);
    assert_eq!(cell.latches.len(), 1);
    let group = cell.latches.first().ok_or("no latch group")?;
    assert_eq!(
        (group.variable1.as_str(), group.variable2.as_str()),
        ("IQ", "IQN")
    );
    assert_eq!(group.enable, Some(Expr::parse("GATE")?));
    assert_eq!(group.data_in, Some(Expr::parse("D")?));
    assert_eq!(group.clear, Some(Expr::parse("!RN")?));
    assert_eq!(group.preset, Some(Expr::parse("!SN")?));
    assert_eq!(
        (group.clear_preset_var1, group.clear_preset_var2),
        (Some(ClearPreset::Low), Some(ClearPreset::High))
    );
    // The outputs are the state variables, and a supplied state decides them.
    let (q, qn) = (
        function(pin_of(cell, "Q")?)?,
        function(pin_of(cell, "QN")?)?,
    );
    assert!(q.eval(&|name| (name == "IQ").then_some(true)));
    assert!(!q.eval(&|_| Some(false)));
    assert!(qn.eval(&|name| (name == "IQN").then_some(true)));
    assert!(!qn.eval(&|name| (name == "IQ").then_some(true)));
    // The inputs evaluate against the pins.
    let clear = group.clear.as_ref().ok_or("no clear")?;
    assert!(clear.eval(&|name| Some(name != "RN")));
    let enable = group.enable.as_ref().ok_or("no enable")?;
    assert!(enable.eval(&|name| (name == "GATE").then_some(true)));
    assert!(!enable.eval(&|name| (name == "D").then_some(true)));

    // An SR latch has neither enable nor data_in.
    let src = sequential_cell(
        &["S", "R"],
        &latch(
            "IQ, IQN",
            concat!(
                "      clear : \"S'\";\n",
                "      preset : \"R'\";\n",
                "      clear_preset_var1 : N;\n",
                "      clear_preset_var2 : N;\n",
            ),
        ),
        &[("Q", "IQ")],
    );
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    let group = cell.latches.first().ok_or("no latch group")?;
    assert_eq!((&group.enable, &group.data_in), (&None, &None));
    assert_eq!(group.clear, Some(Expr::parse("S'")?));
    assert_eq!(
        (group.clear_preset_var1, group.clear_preset_var2),
        (Some(ClearPreset::NoChange), Some(ClearPreset::NoChange))
    );

    // Two latch groups in one cell, as a retention cell has, are kept in file
    // order; a group may follow the pins and name another group's state.
    let src = sequential_cell(
        &["D", "G"],
        concat!(
            "    pin (Q) { direction : output; function : \"IQ\"; }\n",
            "    latch (IQ, IQN) { enable : \"G\"; data_in : \"D\"; }\n",
            "    latch (BK, BKN) { enable : \"RET'\"; data_in : \"IQ\"; }\n",
            "    pin (RET) { direction : input; }\n",
        ),
        &[],
    );
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    let names: Vec<_> = cell.latches.iter().map(states_of).collect();
    assert_eq!(names, [("IQ", "IQN"), ("BK", "BKN")]);
    assert_eq!(cell.latches[1].data_in, Some(Expr::parse("IQ")?));
    assert_eq!(cell.latches[1].enable, Some(Expr::parse("RET'")?));
    assert_eq!(cell.pins.len(), 4);
    Ok(())
}

/// The names of the two state variables of a `latch` group.
fn states_of(group: &chronos::liberty::Latch) -> (&str, &str) {
    (group.variable1.as_str(), group.variable2.as_str())
}

#[test]
fn ff_groups_read_their_clock_next_state_and_reset_data() -> R<()> {
    // The manual's single-stage D flip-flop with negative clear and preset
    // (Liberty Reference Manual R-2020.09, ch. 2, "ff Group", Example 19),
    // written after the pins it names.
    let src = sequential_cell(
        &["D", "CP", "CD", "PD"],
        &ff(
            "IQ, IQN",
            concat!(
                "      next_state : \"D\";\n",
                "      clocked_on : \"CP\";\n",
                "      clear : \"CD'\";\n",
                "      preset : \"PD'\";\n",
                "      clear_preset_var1 : L;\n",
                "      clear_preset_var2 : L;\n",
            ),
        ),
        &[("Q", "IQ"), ("QN", "IQN")],
    );
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    let group = flip_flop(cell)?;
    assert_eq!(states(group), ("IQ", "IQN"));
    assert_eq!(group.clocked_on, Expr::parse("CP")?);
    assert_eq!(group.next_state, Expr::parse("D")?);
    assert_eq!(group.clear, Some(Expr::parse("CD'")?));
    assert_eq!(group.clear, Some(Expr::parse("!CD")?));
    assert_eq!(group.preset, Some(Expr::parse("PD'")?));
    assert_eq!(
        (group.clear_preset_var1, group.clear_preset_var2),
        (Some(ClearPreset::Low), Some(ClearPreset::Low))
    );
    assert!(cell.latches.is_empty());

    // Toggle and unknown, and every value written as a bare word.
    let src = sequential_cell(
        &["D", "CP", "CD", "PD"],
        &ff(
            "IQ, IQN",
            concat!(
                "      clocked_on : CP;\n",
                "      next_state : D;\n",
                "      clear : CD';\n",
                "      preset : PD';\n",
                "      clear_preset_var1 : T;\n",
                "      clear_preset_var2 : X;\n",
            ),
        ),
        &[],
    );
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    let group = flip_flop(cell)?;
    assert_eq!(group.clocked_on, Expr::parse("CP")?);
    assert_eq!(group.next_state, Expr::parse("D")?);
    assert_eq!(group.clear, Some(Expr::parse("CD'")?));
    assert_eq!(
        (group.clear_preset_var1, group.clear_preset_var2),
        (Some(ClearPreset::Toggle), Some(ClearPreset::Unknown))
    );

    // A next state that depends on the current one names the first state
    // variable, as a JK flip-flop's does: Q+ = J Q' + K' Q.
    let src = sequential_cell(
        &["J", "K", "CP"],
        &ff(
            "IQ, IQN",
            concat!(
                "      clocked_on : \"CP\";\n",
                "      next_state : \"J IQ' + K' IQ\";\n",
            ),
        ),
        &[("Q", "IQ")],
    );
    let loaded = load(&src)?;
    let group = flip_flop(cell_of(&loaded, "c")?)?;
    assert_eq!(group.next_state, Expr::parse("(J & !IQ) | (!K & IQ)")?);
    truth_table(&group.next_state, &["J", "K", "IQ"], |v| {
        v[0] & !v[2] | !v[1] & v[2]
    });

    // A function may name a pin that is declared after it.
    let src = library(
        "  cell (c) {\n    pin (Y) { direction : output; function : \"A B'\"; }\n    pin (A) { direction : input; }\n    pin (B) { direction : input; }\n  }\n",
    );
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    assert_eq!(pin_of(cell, "Y")?.function, Some(Expr::parse("A & !B")?));

    // An `ff` group inside a `test_cell` group is scan modelling, which is not read.
    let src = library(
        "  cell (c) {\n    pin (D) { direction : input; }\n    test_cell () {\n      ff (TQ, TQN) { clocked_on : \"TX\"; next_state : \"TD\"; }\n      pin (TQ) { direction : output; function : \"TQ\"; }\n    }\n  }\n",
    );
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    assert_eq!(cell.ff, None);
    assert_eq!(cell.pins.len(), 1);
    Ok(())
}

#[test]
fn a_bad_function_is_an_error_at_the_attribute() {
    type Expected = fn(&str) -> R<LibertyError>;

    // A cell with the one input A and the output Y, whose function is `text`.
    let one_pin = |text: &str| sequential_cell(&["A"], "", &[("Y", text)]);
    /// `A` inside `depth` parentheses.
    fn nested(depth: usize) -> String {
        format!("{}A{}", "(".repeat(depth), ")".repeat(depth))
    }

    let cases: Vec<(&str, String, Expected)> = vec![
        (
            "an undefined name",
            one_pin("A B"),
            |src| {
                Ok(LibertyError::UnknownName {
                    text: "B".to_owned(),
                    span: quoted(src, "\"A B\"", 0, 2..3)?,
                })
            },
        ),
        (
            "a function of names that are none of the cell's",
            one_pin("B"),
            |src| {
                Ok(LibertyError::UnknownName {
                    text: "B".to_owned(),
                    span: quoted(src, "\"B\"", 0, 0..1)?,
                })
            },
        ),
        (
            "a pin of another cell",
            library(
                "  cell (c) {\n    pin (A) { direction : input; }\n    pin (Y) { direction : output; function : \"B\"; }\n  }\n  cell (d) {\n    pin (B) { direction : input; }\n  }\n",
            ),
            |src| {
                Ok(LibertyError::UnknownName {
                    text: "B".to_owned(),
                    span: quoted(src, "\"B\"", 0, 0..1)?,
                })
            },
        ),
        (
            "a state variable that no group declares",
            one_pin("IQ"),
            |src| {
                Ok(LibertyError::UnknownName {
                    text: "IQ".to_owned(),
                    span: quoted(src, "\"IQ\"", 0, 0..2)?,
                })
            },
        ),
        (
            "an unbalanced parenthesis",
            one_pin("(A"),
            |src| Ok(LibertyError::Expression {
                attribute: "function",
                source: parse_error(quoted(src, "\"(A\"", 0, 2..2)?, "expected ')', found the end of the expression"),
            }),
        ),
        (
            "a closing parenthesis without its opening",
            one_pin("A)"),
            |src| Ok(LibertyError::Expression {
                attribute: "function",
                source: parse_error(
                    quoted(src, "\"A)\"", 0, 1..2)?,
                    "expected an operator or the end of the expression, found ')'",
                ),
            }),
        ),
        (
            "an operator without its operand",
            one_pin("A &"),
            |src| Ok(LibertyError::Expression {
                attribute: "function",
                source: parse_error(quoted(src, "\"A &\"", 0, 3..3)?, "expected an expression, found the end of the expression"),
            }),
        ),
        (
            "an empty function",
            one_pin(""),
            |src| Ok(LibertyError::Expression {
                attribute: "function",
                source: parse_error(quoted(src, "\"\"", 0, 0..0)?, "expected an expression, found the end of the expression"),
            }),
        ),
        (
            "a function of white space",
            one_pin("  "),
            |src| Ok(LibertyError::Expression {
                attribute: "function",
                source: parse_error(quoted(src, "\"  \"", 0, 2..2)?, "expected an expression, found the end of the expression"),
            }),
        ),
        (
            "an inversion after nothing",
            one_pin("'A"),
            |src| Ok(LibertyError::Expression {
                attribute: "function",
                source: parse_error(
                    quoted(src, "\"'A\"", 0, 0..1)?,
                    "expected an expression, found '''",
                ),
            }),
        ),
        (
            "a name after a complete expression",
            one_pin("A'B"),
            |src| Ok(LibertyError::Expression {
                attribute: "function",
                source: parse_error(
                    quoted(src, "\"A'B\"", 0, 2..3)?,
                    "expected an operator or the end of the expression, found 'B'",
                ),
            }),
        ),
        (
            "a character that is no operator",
            one_pin("A ~ B"),
            |src| Ok(LibertyError::Expression {
                attribute: "function",
                source: parse_error(
                    quoted(src, "\"A ~ B\"", 0, 2..3)?,
                    "expected an operator or the end of the expression, found '~'",
                ),
            }),
        ),
        (
            "an undeclared quoted pin name",
            one_pin(r#"\"1A\""#),
            |src| Ok(LibertyError::UnknownName {
                text: "1A".to_owned(),
                span: span_of(src, "1A", 0)?,
            }),
        ),
        (
            "parentheses nested deeper than the limit",
            one_pin(&nested(MAX_NESTING + 1)),
            |src| Ok(LibertyError::Expression {
                attribute: "function",
                source: parse_error(
                    quoted(
                        src,
                        &format!("\"{}\"", nested(MAX_NESTING + 1)),
                        0,
                        MAX_NESTING..MAX_NESTING + 1,
                    )?,
                    &format!("parentheses and inversions may not nest deeper than {MAX_NESTING} levels"),
                ),
            }),
        ),
        (
            "inversions nested deeper than the limit",
            one_pin(&format!("A{}", "'".repeat(MAX_NESTING + 1))),
            |src| Ok(LibertyError::Expression {
                attribute: "function",
                source: parse_error(
                    quoted(src, &format!("\"A{}\"", "'".repeat(MAX_NESTING + 1)), 0, MAX_NESTING + 1..MAX_NESTING + 2)?,
                    &format!("parentheses and inversions may not nest deeper than {MAX_NESTING} levels"),
                ),
            }),
        ),
    ];

    let mut seen = std::collections::BTreeSet::new();
    for (name, src, expected) in &cases {
        assert!(seen.insert(*name), "two cases named {name:?}");
        let got = load(src).err();
        let wanted = expected(src);
        match wanted {
            Ok(expected) => assert_eq!(got, Some(expected), "{name}:\n{src}"),
            Err(why) => {
                panic!("{name}: its expected error is not well-formed ({why}); got {got:?}\n{src}")
            }
        }
    }
    assert_eq!(cases.len(), 15, "every case above ran");
}

#[test]
fn sequential_state_names_must_be_nonempty_and_distinct() -> R<()> {
    for (args, offending, occurrence) in [
        (r#""", IQN"#, r#""""#, 0),
        (r#"IQ, """#, r#""""#, 0),
        ("IQ, IQ", "IQ", 1),
        (r#"IQ, "IQ""#, r#""IQ""#, 0),
    ] {
        for (kind, group) in [
            ("ff", ff(args, "clocked_on : CP; next_state : D;")),
            ("latch", latch(args, "")),
        ] {
            let src = sequential_cell(&["D", "CP"], &group, &[]);
            assert_eq!(
                load(&src).expect_err("invalid state variable"),
                LibertyError::StateVariables {
                    group: kind,
                    span: span_of(&src, offending, occurrence)?,
                }
            );
        }
    }
    Ok(())
}

#[test]
fn a_bad_sequential_group_is_an_error_at_the_statement() {
    type Expected = fn(&str) -> R<LibertyError>;

    let clocked = "      clocked_on : \"CP\";\n      next_state : \"D\";\n";
    let d_flip_flop = ["D", "CP"];

    let cases: Vec<(&str, String, Expected)> = vec![
        (
            "an ff group with one state variable",
            sequential_cell(&d_flip_flop, &ff("IQ", clocked), &[]),
            |src| {
                Ok(LibertyError::StateVariables {
                    group: "ff",
                    span: span_of(src, "ff", 0)?,
                })
            },
        ),
        (
            "an ff group without state variables",
            sequential_cell(&d_flip_flop, &ff("", clocked), &[]),
            |src| {
                Ok(LibertyError::StateVariables {
                    group: "ff",
                    span: span_of(src, "ff", 0)?,
                })
            },
        ),
        (
            "a latch group with three state variables",
            sequential_cell(&["G", "D"], &latch("IQ, IQN, IQ2", "      enable : \"G\";\n      data_in : \"D\";\n"), &[]),
            |src| {
                Ok(LibertyError::StateVariables {
                    group: "latch",
                    span: span_of(src, "latch", 0)?,
                })
            },
        ),
        (
            "an ff group without clocked_on",
            sequential_cell(&d_flip_flop, &ff("IQ, IQN", "      next_state : \"D\";\n"), &[]),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "ff",
                    attribute: "clocked_on",
                    span: span_of(src, "ff", 0)?,
                })
            },
        ),
        (
            "an ff group without next_state",
            sequential_cell(&d_flip_flop, &ff("IQ, IQN", "      clocked_on : \"CP\";\n"), &[]),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "ff",
                    attribute: "next_state",
                    span: span_of(src, "ff", 0)?,
                })
            },
        ),
        (
            "an ff group with neither, which names the clock first",
            sequential_cell(&d_flip_flop, &ff("IQ, IQN", ""), &[]),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "ff",
                    attribute: "clocked_on",
                    span: span_of(src, "ff", 0)?,
                })
            },
        ),
        (
            "a latch with enable but no data_in",
            sequential_cell(&["G"], &latch("IQ, IQN", "      enable : \"G\";\n"), &[]),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "latch",
                    attribute: "data_in",
                    span: span_of(src, "enable : \"G\";", 0)?,
                })
            },
        ),
        (
            "a latch with data_in but no enable",
            sequential_cell(&["D"], &latch("IQ, IQN", "      data_in : \"D\";\n"), &[]),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "latch",
                    attribute: "enable",
                    span: span_of(src, "data_in : \"D\";", 0)?,
                })
            },
        ),
        (
            "clear and preset without a value for both active",
            sequential_cell(
                &["D", "CP", "RN", "SN"],
                &ff("IQ, IQN", &format!("{clocked}      clear : \"!RN\";\n      preset : \"!SN\";\n")),
                &[],
            ),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "ff",
                    attribute: "clear_preset_var1",
                    span: span_of(src, "ff", 0)?,
                })
            },
        ),
        (
            "a value for both active, without clear",
            sequential_cell(
                &["D", "CP", "SN"],
                &ff("IQ, IQN", &format!("{clocked}      preset : \"!SN\";\n      clear_preset_var2 : L;\n")),
                &[],
            ),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "ff",
                    attribute: "clear",
                    span: span_of(src, "clear_preset_var2 : L;", 0)?,
                })
            },
        ),
        (
            "a value for both active, without preset",
            sequential_cell(
                &["D", "CP", "RN"],
                &latch("IQ, IQN", "      enable : \"D\";
      data_in : \"D\";
      clear : \"!RN\";
      clear_preset_var1 : H;
"),
                &[],
            ),
            |src| {
                Ok(LibertyError::MissingAttribute {
                    group: "latch",
                    attribute: "preset",
                    span: span_of(src, "clear_preset_var1 : H;", 0)?,
                })
            },
        ),
        (
            "a value that is not one of the five",
            sequential_cell(
                &["D", "CP", "RN", "SN"],
                &ff("IQ, IQN", &format!("{clocked}      clear : \"!RN\";\n      preset : \"!SN\";\n      clear_preset_var1 : none;\n      clear_preset_var2 : L;\n")),
                &[],
            ),
            |src| {
                Ok(LibertyError::UnknownValue {
                    attribute: "clear_preset_var1",
                    text: "none".to_owned(),
                    span: span_of(src, "none", 0)?,
                })
            },
        ),
        (
            "a second ff group in one cell",
            sequential_cell(&d_flip_flop, &format!("{}{}", ff("IQ, IQN", clocked), ff("IQ2, IQN2", clocked)), &[]),
            |src| {
                Ok(LibertyError::DuplicateGroup {
                    group: "ff",
                    span: span_of(src, "ff", 1)?,
                })
            },
        ),
        (
            "an expression that does not parse in clocked_on",
            sequential_cell(&d_flip_flop, &ff("IQ, IQN", "      clocked_on : \"CP (CP\";\n      next_state : \"D\";\n"), &[]),
            |src| {
                Ok(LibertyError::Expression {
                    attribute: "clocked_on",
                    source: parse_error(
                        quoted(src, "\"CP (CP\"", 0, 6..6)?,
                        "expected ')', found the end of the expression",
                    ),
                })
            },
        ),
        (
            "an empty next_state",
            sequential_cell(&d_flip_flop, &ff("IQ, IQN", "      clocked_on : \"CP\";\n      next_state : \"\";\n"), &[]),
            |src| {
                Ok(LibertyError::Expression {
                    attribute: "next_state",
                    source: parse_error(quoted(src, "\"\"", 0, 0..0)?, "expected an expression, found the end of the expression"),
                })
            },
        ),
        (
            "an undefined name in next_state",
            sequential_cell(&d_flip_flop, &ff("IQ, IQN", "      clocked_on : \"CP\";\n      next_state : \"D X\";\n"), &[]),
            |src| {
                Ok(LibertyError::UnknownName {
                    text: "X".to_owned(),
                    span: quoted(src, "\"D X\"", 0, 2..3)?,
                })
            },
        ),
        (
            "an undefined name in a latch's enable",
            sequential_cell(&["D"], &latch("IQ, IQN", "      enable : \"G\";\n      data_in : \"D\";\n"), &[]),
            |src| {
                Ok(LibertyError::UnknownName {
                    text: "G".to_owned(),
                    span: quoted(src, "\"G\"", 0, 0..1)?,
                })
            },
        ),
        (
            "clocked_on given twice",
            sequential_cell(&d_flip_flop, &ff("IQ, IQN", "      clocked_on : \"CP\";\n      next_state : \"D\";\n      clocked_on : \"CP\";\n"), &[]),
            |src| {
                Ok(LibertyError::DuplicateAttribute {
                    attribute: "clocked_on",
                    span: span_of(src, "clocked_on : \"CP\";", 1)?,
                })
            },
        ),
        (
            "a function written as a list",
            library("  cell (c) {\n    pin (A) { direction : input; }\n    pin (Y) { direction : output; function ( \"A\" ); }\n  }\n"),
            |src| {
                Ok(LibertyError::AttributeForm {
                    attribute: "function",
                    span: span_of(src, "function ( \"A\" );", 0)?,
                })
            },
        ),
        (
            "a function of an empty list",
            library("  cell (c) {\n    pin (A) { direction : input; }\n    pin (Y) { direction : output; function : A; }\n    pin (Z) { direction : output; function : \"\"; }\n  }\n"),
            |src| {
                Ok(LibertyError::Expression {
                    attribute: "function",
                    source: parse_error(quoted(src, "\"\"", 0, 0..0)?, "expected an expression, found the end of the expression"),
                })
            },
        ),
    ];

    let mut seen = std::collections::BTreeSet::new();
    for (name, src, expected) in &cases {
        assert!(seen.insert(*name), "two cases named {name:?}");
        let got = load(src).err();
        let wanted = expected(src);
        match wanted {
            Ok(expected) => assert_eq!(got, Some(expected), "{name}:\n{src}"),
            Err(why) => {
                panic!("{name}: its expected error is not well-formed ({why}); got {got:?}\n{src}")
            }
        }
    }
    assert_eq!(cases.len(), 20, "every case above ran");
}

#[test]
fn expression_errors_display_like_compiler_diagnostics() -> R<()> {
    let src = sequential_cell(&["A"], "", &[("Y", "A B")]);
    let error = load(&src).expect_err("B is no pin of the cell");
    let at = quoted(&src, "\"A B\"", 0, 2..3)?;
    assert_eq!(
        error.to_string(),
        format!(
            "{}: \"B\" names no pin or state variable of the cell",
            at.start
        )
    );
    assert_eq!(error.span(), at);
    assert!(std::error::Error::source(&error).is_none());

    let src = sequential_cell(&["A"], "", &[("Y", "(A")]);
    let error = load(&src).expect_err("an unbalanced parenthesis");
    let at = quoted(&src, "\"(A\"", 0, 2..2)?;
    assert_eq!(
        error.to_string(),
        format!(
            "{}: \"function\" is not a boolean expression: expected ')', found the end of the expression",
            at.start
        )
    );
    assert_eq!(error.span(), at);
    let source = std::error::Error::source(&error).ok_or("an expression error has a source")?;
    assert!(source.is::<ParseError>());
    assert_eq!(
        source.downcast_ref::<ParseError>(),
        Some(&parse_error(
            at,
            "expected ')', found the end of the expression"
        ))
    );

    let src = sequential_cell(
        &["D", "CP"],
        &ff(
            "IQ",
            "      clocked_on : \"CP\";\n      next_state : \"D\";\n",
        ),
        &[],
    );
    let error = load(&src).expect_err("one state variable");
    assert_eq!(
        error.to_string(),
        format!(
            "{}: ff group needs exactly two distinct, nonempty state variable names",
            span_of(&src, "ff", 0)?.start
        )
    );

    let src = sequential_cell(
        &["D", "CP"],
        &format!(
            "{}{}",
            ff(
                "IQ, IQN",
                "      clocked_on : \"CP\";\n      next_state : \"D\";\n"
            ),
            ff(
                "IQ, IQN",
                "      clocked_on : \"CP\";\n      next_state : \"D\";\n"
            )
        ),
        &[],
    );
    let error = load(&src).expect_err("two ff groups");
    assert_eq!(
        error.to_string(),
        format!(
            "{}: ff group is given twice in one cell",
            span_of(&src, "ff", 1)?.start
        )
    );

    let src = sequential_cell(&["G"], &latch("IQ, IQN", "      enable : \"G\";\n"), &[]);
    let error = load(&src).expect_err("enable without data_in");
    assert_eq!(
        error.to_string(),
        format!(
            "{}: latch group without data_in",
            span_of(&src, "enable : \"G\";", 0)?.start
        )
    );
    Ok(())
}

#[test]
fn long_functions_and_deep_nesting_read_or_error_without_a_crash() -> R<()> {
    // 4,000 inputs ANDed into one output: one node, read in one pass.
    let count = 4_000;
    let mut body = String::new();
    for n in 0..count {
        body.push_str(&format!("    pin (I{n}) {{ direction : input; }}\n"));
    }
    let text: Vec<String> = (0..count).map(|n| format!("I{n}")).collect();
    body.push_str(&format!(
        "    pin (Y) {{ direction : output; function : \"{}\"; }}\n",
        text.join(" & ")
    ));
    let loaded = load(&cell(&body))?;
    let cell = cell_of(&loaded, "c")?;
    let y = function(pin_of(cell, "Y")?)?;
    assert!(matches!(y, Expr::And(terms) if terms.len() == count));
    assert!(y.eval(&|_| Some(true)));
    assert!(!y.eval(&|name| Some(name != "I7")));

    // As many levels of parentheses, and of inversions, as the limit read;
    // one more is an error at the operator that is one too many.
    let parens = |depth: usize| format!("{}A{}", "(".repeat(depth), ")".repeat(depth));
    let inversions = |depth: usize| format!("{}A", "!".repeat(depth));
    let forms: [fn(usize) -> String; 2] = [parens, inversions];
    for make in forms {
        let src = sequential_cell(&["A"], "", &[("Y", &make(MAX_NESTING))]);
        let at_limit = load(&src)?;
        assert_eq!(
            function(pin_of(cell_of(&at_limit, "c")?, "Y")?)?,
            &Expr::parse(&make(MAX_NESTING))?
        );

        let too_deep = make(MAX_NESTING + 1);
        let src = sequential_cell(&["A"], "", &[("Y", &too_deep)]);
        let error = load(&src).expect_err("one level too deep");
        assert_eq!(
            error.to_string(),
            format!(
                "{}: \"function\" is not a boolean expression: parentheses and inversions may not nest deeper than {MAX_NESTING} levels",
                quoted(&src, &format!("\"{too_deep}\""), 0, MAX_NESTING..MAX_NESTING + 1)?.start
            )
        );
    }
    // A chain far longer than the limit is still one flat node.
    let text = format!("A{}", " ^ A".repeat(5_000));
    let loaded = load(&sequential_cell(&["A"], "", &[("Y", &text)]))?;
    let cell = cell_of(&loaded, "c")?;
    assert!(matches!(function(pin_of(cell, "Y")?)?, Expr::Xor(_)));
    Ok(())
}

#[test]
fn random_function_texts_load_or_error_without_panicking() -> R<()> {
    /// A small deterministic generator, so the test needs no dependency.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    let tokens = [
        "A", "B", "IQ", "IQN", "X", "!", "'", "&", "*", "|", "+", "^", "(", ")", " ", "", "\t",
        "\\", "\\\"", "0", "1", "é", "~",
    ];
    let mut rng = Rng(0x59);
    let (mut loaded, mut rejected) = (0, 0);
    for _ in 0..8_000 {
        let count = (rng.next() % 14) as usize;
        let text: String = (0..count)
            .map(|_| tokens[(rng.next() % tokens.len() as u64) as usize])
            .collect();
        let (written, next_state) = if rng.next().is_multiple_of(2) {
            (text.as_str(), "D")
        } else {
            ("A", text.as_str())
        };
        let src = sequential_cell(
            &["A", "B", "D", "CP"],
            &ff(
                "IQ, IQN",
                &format!("      clocked_on : \"CP\";\n      next_state : \"{next_state}\";\n"),
            ),
            &[("Y", written)],
        );
        match load(&src) {
            Ok(library) => {
                loaded += 1;
                let cell = cell_of(&library, "c")?;
                let _ = function(pin_of(cell, "Y")?)?.eval(&|name| Some(name == "A"));
                let _ = flip_flop(cell)?.next_state.eval(&|_| Some(false));
            }
            Err(error) => {
                rejected += 1;
                assert!(error.span().end.offset <= src.len(), "{text:?}: {error}");
                assert!(!error.to_string().is_empty(), "{text:?}");
            }
        }
    }
    assert!(
        loaded > 100 && rejected > 100,
        "{loaded} loaded, {rejected} rejected"
    );
    Ok(())
}

#[test]
fn every_truncation_of_the_stdcells_fixture_loads_or_errors_without_panicking() -> R<()> {
    let src = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(STDCELLS))?;
    assert!(load(&src).is_ok());

    let (mut whole, mut cut) = (0, 0);
    for (offset, _) in src.char_indices() {
        let outcome = parse(&src[..offset])
            .map_err(LibertyError::from)
            .and_then(|file| Library::from_ast(&file));
        match outcome {
            Ok(library) => {
                assert_eq!(library.cells.len(), count_groups(&src, "  cell ("));
                whole += 1;
            }
            Err(error) => {
                assert!(error.span().end.offset <= offset, "{error}");
                assert!(!error.to_string().is_empty());
                cut += 1;
            }
        }
    }
    assert_eq!(whole, 1, "only the text without its final newline loads");
    assert!(cut > 900, "{cut}");
    Ok(())
}

// ---------------------------------------------------------------------------
// Bus and bundle members named by functions.
// ---------------------------------------------------------------------------

/// The body of a `type` group of two members, 0 and 1: a width alone.
const PAIR: &str = "    base_type : array;\n    data_type : bit;\n    bit_width : 2;\n";

/// The body of a `type` group of the four members 3, 2, 1 and 0.
const WORD4: &str =
    "    base_type : array;\n    data_type : bit;\n    bit_width : 4;\n    bit_from : 3;\n    bit_to : 0;\n    downto : true;\n";

/// A `type` group called `name` at the library level, whose body is `items`.
fn bus_type(name: &str, items: &str) -> String {
    format!("  type ({name}) {{\n{items}  }}\n")
}

/// A `bus` group called `name` in a cell, whose body is `items`.
fn bus(name: &str, items: &str) -> String {
    format!("    bus ({name}) {{\n{items}    }}\n")
}

/// A `bundle` group called `name` in a cell, whose body is `items`.
fn bundle(name: &str, items: &str) -> String {
    format!("    bundle ({name}) {{\n{items}    }}\n")
}

/// An input pin of a cell.
fn input(name: &str) -> String {
    format!("    pin ({name}) {{ direction : input; }}\n")
}

/// An output pin of a cell whose function is `function`.
fn output(name: &str, function: &str) -> String {
    format!("    pin ({name}) {{ direction : output; function : \"{function}\"; }}\n")
}

/// A library with `UNITS`, `TEMPLATE`, the library-level text `items` and
/// one cell `c` whose body is `body`.
fn bus_library(items: &str, body: &str) -> String {
    library(&format!("{items}  cell (c) {{\n{body}  }}\n"))
}

/// A library whose bus `A` has the two members of `PAIR`, and a cell with an
/// output whose function is `member`.
fn beyond(member: &str) -> String {
    bus_library(
        &bus_type("t", PAIR),
        &format!(
            "{}{}",
            bus("A", "      bus_type : t;\n"),
            output("Y", member)
        ),
    )
}

#[test]
fn the_bus_bundle_fixture_loads_and_its_functions_evaluate() -> R<()> {
    let library = load(&fixture(BUS_BUNDLE)?)?;
    let names: Vec<_> = library
        .cells
        .iter()
        .map(|cell| cell.name.as_str())
        .collect();
    assert_eq!(names, ["bus_inv", "bundle_buf"]);

    // Members named by pin groups of the bus, one inside a range the bus
    // names, one that the bus type alone declares, and the bus itself.
    let inv = cell_of(&library, "bus_inv")?;
    for (pin, text) in [
        ("Y0", "A[0]'"),
        ("Y1", "!A[1]"),
        ("Y2", "!A[2] & OE"),
        ("YQ", "A[3]"),
        ("ANY", "A + OE"),
        ("S1", "S[1]"),
    ] {
        assert_eq!(function(pin_of(inv, pin)?)?, &Expr::parse(text)?, "{pin}");
    }
    truth_table(function(pin_of(inv, "Y0")?)?, &["A[0]"], |v| !v[0]);
    truth_table(function(pin_of(inv, "Y1")?)?, &["A[1]"], |v| !v[0]);
    truth_table(function(pin_of(inv, "Y2")?)?, &["A[2]", "OE"], |v| {
        !v[0] & v[1]
    });
    // The quoted spelling names the same member as the bare one.
    truth_table(function(pin_of(inv, "YQ")?)?, &["A[3]"], |v| v[0]);
    // The bus is a name too, answered by the assignment as written.
    truth_table(function(pin_of(inv, "ANY")?)?, &["A", "OE"], |v| {
        v[0] | v[1]
    });
    // `pair` gives only a width: its members are 0 and 1.
    truth_table(function(pin_of(inv, "S1")?)?, &["S[1]"], |v| v[0]);
    // The buses are read for their names only: no member is a pin of the model.
    let pins: Vec<_> = inv.pins.iter().map(|pin| pin.name.as_str()).collect();
    assert_eq!(pins, ["OE", "Y0", "Y1", "Y2", "YQ", "ANY", "S1"]);

    // The members of the bundle, one of which has a pin group of its own,
    // and the bundle itself.
    let buf = cell_of(&library, "bundle_buf")?;
    for (pin, text) in [
        ("Q0", "D0"),
        ("Q3", "D3 & EN"),
        ("QN1", "D1'"),
        ("ALL", "D EN"),
    ] {
        assert_eq!(function(pin_of(buf, pin)?)?, &Expr::parse(text)?, "{pin}");
    }
    truth_table(function(pin_of(buf, "Q0")?)?, &["D0"], |v| v[0]);
    truth_table(function(pin_of(buf, "Q3")?)?, &["D3", "EN"], |v| {
        v[0] & v[1]
    });
    truth_table(function(pin_of(buf, "QN1")?)?, &["D1"], |v| !v[0]);
    truth_table(function(pin_of(buf, "ALL")?)?, &["D", "EN"], |v| {
        v[0] & v[1]
    });
    let pins: Vec<_> = buf.pins.iter().map(|pin| pin.name.as_str()).collect();
    assert_eq!(pins, ["EN", "Q0", "Q3", "QN1", "ALL"]);
    Ok(())
}

#[test]
fn a_function_names_the_members_of_a_bus_and_of_a_bundle() -> R<()> {
    // (the output, its function, the names the function uses, and its table)
    type Named = (
        &'static str,
        &'static str,
        &'static [&'static str],
        fn(&[bool]) -> bool,
    );
    let cases: Vec<Named> = vec![
        ("Y", "Z[2]'", &["Z[2]"], |v| !v[0]),
        ("W", "Z & EN", &["Z", "EN"], |v| v[0] & v[1]),
        ("V", "D1 + EN", &["D1", "EN"], |v| v[0] | v[1]),
        ("U", "D'", &["D"], |v| !v[0]),
    ];
    let mut body = input("EN");
    body.push_str(&bus(
        "Z",
        "      bus_type : word;\n      direction : input;\n",
    ));
    body.push_str(&bundle(
        "D",
        "      members (D0, D1);\n      direction : input;\n",
    ));
    for (pin, text, _, _) in &cases {
        body.push_str(&output(pin, text));
    }
    let loaded = load(&bus_library(&bus_type("word", WORD4), &body))?;
    let cell = cell_of(&loaded, "c")?;
    for (pin, text, names, table) in &cases {
        let expr = function(pin_of(cell, pin)?)?;
        assert_eq!(expr, &Expr::parse(text)?, "{pin}");
        // The assignment is asked for each name by the text it was written
        // with: a name it does not list reads as false.
        truth_table(expr, names, table);
    }
    Ok(())
}

#[test]
fn bus_members_are_declared_by_pin_groups_by_the_bus_type_and_by_the_naming_style() -> R<()> {
    // An output pin and the function it was written with.
    type Loaded = (String, &'static str);
    let read = |src: &str, cases: &[Loaded]| -> R<()> {
        let loaded =
            load(src).map_err(|why| -> Box<dyn Error> { format!("{why}\n{src}").into() })?;
        let cell = cell_of(&loaded, "c")?;
        for (pin, text) in cases {
            assert_eq!(function(pin_of(cell, pin)?)?, &Expr::parse(text)?, "{pin}");
        }
        Ok(())
    };
    let outputs = |members: &[&'static str]| -> Vec<Loaded> {
        members
            .iter()
            .enumerate()
            .map(|(n, member)| (format!("Y{n}"), *member))
            .collect()
    };

    // A pin group of the bus names its member, quoted or bare, and a range
    // of members as well, whichever way the range runs.
    let mut body = bus(
        "Z",
        "      direction : input;\n      pin (\"Z[0]\") { direction : input; }\n      pin (Z[3]) { direction : input; }\n      pin (Z[5:6]) { direction : input; }\n      pin (Z[9:8]) { direction : input; }\n",
    );
    let explicit = [
        ("A", "Z[0]"),
        ("B", "Z[3]"),
        ("C", "Z[5] Z[6]"),
        ("D", "Z[9] + Z[8]"),
        ("E", "Z"),
    ];
    for (pin, text) in explicit {
        body.push_str(&output(pin, text));
    }
    let cases: Vec<Loaded> = explicit
        .iter()
        .map(|&(pin, text)| (pin.to_owned(), text))
        .collect();
    read(&bus_library("", &body), &cases)?;

    // The bus type declares the members, however its attributes are given.
    let kinds: Vec<(&str, &[&str])> = vec![
        // From 0 to 3, low to high: the manual's Example 11.
        ("    base_type : array;\n    data_type : bit;\n    bit_width : 4;\n    bit_from : 0;\n    bit_to : 3;\n    downto : false;\n", &["A[0]", "A[1]", "A[2]", "A[3]"]),
        // From 3, four members, high to low: the manual's Example 12.
        ("    base_type : array;\n    data_type : bit;\n    bit_width : 4;\n    bit_from : 3;\n    downto : true;\n", &["A[0]", "A[1]", "A[2]", "A[3]"]),
        // A width alone counts up from 0: the manual's Example 17.
        (PAIR, &["A[0]", "A[1]"]),
        // From 7 to 0 with no `downto`: the two ends fix the members.
        ("    base_type : array;\n    data_type : bit;\n    bit_width : 8;\n    bit_from : 7;\n    bit_to : 0;\n", &["A[0]", "A[4]", "A[7]"]),
    ];
    for (kind, members) in &kinds {
        let cases = outputs(members);
        let mut body = bus("A", "      bus_type : t;\n      direction : input;\n");
        for (pin, text) in &cases {
            body.push_str(&output(pin, text));
        }
        read(&bus_library(&bus_type("t", kind), &body), &cases)?;
    }

    // The type may be defined in the cell itself, and every name may be quoted.
    let src = bus_library(
        "",
        &format!(
            "    type (\"local\") {{\n      base_type : array;\n      data_type : bit;\n      bit_width : 2;\n    }}\n{}{}{}",
            bus("\"A\"", "      bus_type : \"local\";\n      direction : input;\n"),
            output("Y0", "A[0]"),
            output("Y1", "A[1]")
        ),
    );
    read(&src, &outputs(&["A[0]", "A[1]"]))?;

    // The library's `bus_naming_style` spells each member's name. A member
    // the grammar cannot write bare, or one that begins with a number, is
    // written in escaped quotes (the manual's "Pin Names as Function
    // Arguments").
    type Styled = (
        &'static str,
        &'static [(&'static str, &'static str, &'static str)],
    );
    let styles: Vec<Styled> = vec![
        (
            "Bus%sPin%d",
            &[
                ("Y0", "BusAPin0", "BusAPin0"),
                ("Y1", r#"\"BusAPin1\""#, "BusAPin1"),
            ],
        ),
        (
            "%d_of_%s",
            &[
                ("Y0", r#"\"0_of_A\""#, "0_of_A"),
                ("Y1", r#"\"1_of_A\""#, "1_of_A"),
                ("Y2", r#"\"1:0_of_A\""#, "1:0_of_A"),
            ],
        ),
        (
            "%s{%d}",
            &[
                ("Y0", r#"\"A{0}\""#, "A{0}"),
                ("Y1", r#"\"A{1}\""#, "A{1}"),
                ("Y2", r#"\"A{0:1}\""#, "A{0:1}"),
            ],
        ),
    ];
    for (style, outputs) in &styles {
        let mut body = bus("A", "      bus_type : t;\n      direction : input;\n");
        for (pin, text, _) in outputs.iter() {
            body.push_str(&output(pin, text));
        }
        let items = format!("  bus_naming_style : \"{style}\";\n{}", bus_type("t", PAIR));
        let loaded = load(&bus_library(&items, &body))
            .map_err(|why| -> Box<dyn Error> { format!("{why}\n{items}{body}").into() })?;
        let cell = cell_of(&loaded, "c")?;
        for (pin, text, member) in outputs.iter() {
            let expr = function(pin_of(cell, pin)?)?;
            assert_eq!(expr, &Expr::parse(text)?, "{style}: {pin}");
            assert!(expr.eval(&|name| Some(name == *member)), "{style}: {pin}");
        }
    }
    Ok(())
}

#[test]
fn a_range_of_members_is_one_name_that_must_be_wholly_declared() -> R<()> {
    // A bus type of the four members 3 to 0: the whole range and any part of
    // it are declared, and the range is read as written.
    let src = bus_library(
        &bus_type("t", WORD4),
        &format!(
            "{}{}{}{}",
            bus("A", "      bus_type : t;\n"),
            output("Y", "!A[0:3]"),
            output("Z", "A[3:0]"),
            output("W", "A[1:2] & A[0]")
        ),
    );
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    assert_eq!(function(pin_of(cell, "Y")?)?, &Expr::parse("!A[0:3]")?);
    assert_eq!(
        function(pin_of(cell, "Z")?)?,
        &Expr::parse(r#"\"A[3:0]\""#)?
    );
    // The range is one name, and an assignment is asked for it as written.
    let whole = function(pin_of(cell, "Y")?)?;
    assert!(whole.eval(&|name| Some(name != "A[0:3]")));
    assert!(!whole.eval(&|name| Some(name == "A[0:3]")));
    // A member of the range is not the range: asked for `A[0:3]`, an
    // assignment that knows only `A[0]` answers nothing.
    assert!(whole.eval(&|name| Some(name == "A[0]")));
    truth_table(function(pin_of(cell, "W")?)?, &["A[1:2]", "A[0]"], |v| {
        v[0] & v[1]
    });

    // Members declared apart cover the range that spans them: the bus `Z` of
    // the manual's Example 18.
    let src = bus_library(
        "",
        &format!(
            "{}{}{}",
            bus("Z", "      direction : output;\n      pin (Z[0:1]) { direction : output; }\n      pin (Z[2]) { direction : output; }\n      pin (Z[3]) { direction : output; }\n"),
            output("Y", "Z[0:3]"),
            output("W", "Z[1:2]")
        ),
    );
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    assert_eq!(function(pin_of(cell, "Y")?)?, &Expr::parse("Z[0:3]")?);
    assert_eq!(function(pin_of(cell, "W")?)?, &Expr::parse("Z[1:2]")?);

    // A bus type and a pin group of the same bus together cover a range that
    // needs them both.
    let three = "    base_type : array;\n    data_type : bit;\n    bit_width : 3;\n    bit_from : 2;\n    bit_to : 0;\n";
    let src = bus_library(
        &bus_type("t", three),
        &format!(
            "{}{}",
            bus(
                "A",
                "      bus_type : t;\n      pin (A[3:4]) { direction : input; }\n"
            ),
            output("Y", "A[0:4]")
        ),
    );
    let loaded = load(&src)?;
    let cell = cell_of(&loaded, "c")?;
    assert_eq!(function(pin_of(cell, "Y")?)?, &Expr::parse("A[0:4]")?);
    Ok(())
}

#[test]
fn styled_ranges_combine_explicit_and_implicit_members() -> R<()> {
    let items = format!("bus_naming_style : \"%s{{%d}}\";\n{}", bus_type("t", PAIR));
    let mut pins = bus("A", "bus_type : t; pin (\"A{3:2}\") {} pin (\"A{5}\") {}");
    pins.push_str(&bundle("D", r#"members ("C{0}", "C{1:2}");"#));
    let read = |name: &str| {
        let body = format!("{pins}{}", output("Y", &format!(r#"\"{name}\""#)));
        load(&bus_library(&items, &body))
    };
    for name in ["A{2}", "A{3:0}", "C{2:0}"] {
        let loaded = read(name)?;
        truth_table(
            function(pin_of(cell_of(&loaded, "c")?, "Y")?)?,
            &[name],
            |v| v[0],
        );
    }
    assert!(
        matches!(read("A{3:5}"), Err(LibertyError::UnknownName { text, .. }) if text == "A{3:5}")
    );
    Ok(())
}

#[test]
fn signed_bus_indices_span_zero() -> R<()> {
    for kind in [
        "bit_from : -1; bit_to : 1; bit_width : 3;",
        "bit_from : 1; bit_width : 3; downto : true;",
    ] {
        let items = bus_type("t", kind);
        let bus = bus("A", "bus_type : t;");
        for (text, name) in [
            ("A[0]", "A[0]"),
            (r#"\"A[-1]\""#, "A[-1]"),
            ("A[-1:1]", "A[-1:1]"),
            ("A[1:-1]", "A[1:-1]"),
        ] {
            let src = bus_library(&items, &format!("{bus}{}", output("Y", text)));
            let loaded = load(&src)?;
            truth_table(
                function(pin_of(cell_of(&loaded, "c")?, "Y")?)?,
                &[name],
                |v| v[0],
            );
        }
        let src = bus_library(&items, &format!("{bus}{}", output("Y", "A[-2]")));
        assert_eq!(
            load(&src).unwrap_err(),
            LibertyError::UnknownName {
                text: "A[-2]".into(),
                span: span_of(&src, "A[-2]", 0)?,
            }
        );
    }
    Ok(())
}

#[test]
fn scalar_declarations_with_range_spellings_are_exact_names() -> R<()> {
    let args = r#""A[0:3]", IQN"#;
    for group in [
        ff(args, "clocked_on : \"1\"; next_state : \"0\";"),
        latch(args, ""),
        input(r#""A[0:3]""#),
        bus(r#""A[0:3]""#, ""),
        bundle(r#""A[0:3]""#, ""),
    ] {
        let src = bus_library("", &format!("{group}{}", output("Y", r#"\"A[0:3]\""#)));
        let loaded = load(&src)?;
        assert_eq!(
            function(pin_of(cell_of(&loaded, "c")?, "Y")?)?,
            &var("A[0:3]")
        );
        let src = bus_library("", &format!("{group}{}", output("Y", r#"\"A[1]\""#)));
        assert_eq!(
            load(&src).unwrap_err(),
            LibertyError::UnknownName {
                text: "A[1]".into(),
                span: span_of(&src, "A[1]", 0)?,
            }
        );
    }
    Ok(())
}

#[test]
fn invalid_type_or_style_leaves_only_explicit_members() -> R<()> {
    for (kind, style, unknown) in [
        ("bit_width : four;", "%s[%d]", "A[0]"),
        ("bit_width : four; bit_to : 1;", "%s[%d]", "A[0]"),
        ("bit_from : first;", "%s[%d]", "A[0]"),
        ("bit_to : last;", "%s[%d]", "A[0]"),
        ("bit_to (last);", "%s[%d]", "A[0]"),
        ("downto : maybe;", "%s[%d]", "A[0]"),
        (PAIR, "%s?%d", "A?1"),
        (PAIR, "@%s_%d", "@A_1"),
        (PAIR, "%d_%s!", "1_A!"),
    ] {
        let items = format!("bus_naming_style : \"{style}\";\n{}", bus_type("t", kind));
        let pins = bus("A", "bus_type : t; pin (A[7:8]) {}");
        let src = bus_library(&items, &format!("{pins}{}", output("Y", "A[8]")));
        load(&src)?;
        let src = bus_library(
            &items,
            &format!("{pins}{}", output("Y", &format!(r#"\"{unknown}\""#))),
        );
        assert_eq!(
            load(&src).unwrap_err(),
            LibertyError::UnknownName {
                text: unknown.into(),
                span: span_of(&src, unknown, 0)?,
            },
            "{kind} {style}"
        );
    }
    Ok(())
}

#[test]
fn a_member_no_group_declares_is_an_unknown_name_at_its_span() {
    // A cell beside another that owns the bus `A`, whose members are 0 and 1.
    let beside_bus = |function: &str| {
        library(&format!(
            "{}  cell (d) {{\n{}  }}\n  cell (c) {{\n{}  }}\n",
            bus_type("t", PAIR),
            bus("A", "      bus_type : t;\n"),
            output("Y", function)
        ))
    };
    // A cell with the bundle `D` of the members D0 and D1, and one output.
    let beside_bundle = |function: &str| {
        bus_library(
            "",
            &format!(
                "{}{}",
                bundle("D", "      members (D0, D1);\n      direction : input;\n"),
                output("Y", function)
            ),
        )
    };
    let pieces = bus_library(
        "",
        &format!(
            "{}{}",
            bus(
                "Z",
                "      direction : output;\n      pin (Z[0]) { direction : output; }\n      pin (Z[2:3]) { direction : output; }\n"
            ),
            output("Y", "Z[0:2]")
        ),
    );
    let unreadable = bus_library(
        &bus_type("t", "    base_type : array;\n    bit_width : four;\n"),
        &format!(
            "{}{}",
            bus("Z", "      bus_type : t;\n"),
            output("Y", "Z[1]")
        ),
    );
    let styled = bus_library(
        &format!("  bus_naming_style : \"%s%d\";\n{}", bus_type("t", PAIR)),
        &format!(
            "{}{}",
            bus("A", "      bus_type : t;\n"),
            output("Y", "A[0]")
        ),
    );
    // (what is undeclared, the source, the function as it stands in it)
    let cases: Vec<(&str, String, String)> = vec![
        (
            "a member beyond the bus type",
            beyond("A[2]"),
            "\"A[2]\"".into(),
        ),
        (
            "a range beyond the bus type",
            beyond("A[1:2]"),
            "\"A[1:2]\"".into(),
        ),
        (
            "a range whose members are declared all but one",
            pieces,
            "\"Z[0:2]\"".into(),
        ),
        (
            "a bus without a bus_type",
            bus_library(
                "",
                &format!(
                    "{}{}",
                    bus("Z", "      pin (\"Z[0]\") { direction : input; }\n"),
                    output("Y", "Z[1]")
                ),
            ),
            "\"Z[1]\"".into(),
        ),
        (
            "a bus_type that names no type of the library",
            bus_library(
                "",
                &format!(
                    "{}{}",
                    bus("Z", "      bus_type : none;\n"),
                    output("Y", "Z[0]")
                ),
            ),
            "\"Z[0]\"".into(),
        ),
        (
            "a bus_type whose width is not a number",
            unreadable,
            "\"Z[1]\"".into(),
        ),
        (
            "a member number with a leading zero",
            beyond("A[01]"),
            "\"A[01]\"".into(),
        ),
        (
            "a range without an end in reach",
            beyond("A[0:18446744073709551615]"),
            "\"A[0:18446744073709551615]\"".into(),
        ),
        (
            "a range too large to be a number",
            beyond("A[0:99999999999999999999]"),
            "\"A[0:99999999999999999999]\"".into(),
        ),
        (
            "a bus_naming_style the manual does not allow",
            styled,
            "\"A[0]\"".into(),
        ),
        (
            "a member of another cell's bus",
            beside_bus("A[0]"),
            "\"A[0]\"".into(),
        ),
        ("a bus of another cell", beside_bus("A"), "\"A\"".into()),
        (
            "a bundle member that is not listed",
            beside_bundle("D2"),
            "\"D2\"".into(),
        ),
        (
            "a bundle that no group declares",
            bus_library("", &output("Y", "D")),
            "\"D\"".into(),
        ),
    ];

    let mut seen = std::collections::BTreeSet::new();
    for (name, src, quoted) in &cases {
        assert!(seen.insert(*name), "two cases named {name:?}");
        let got = load(src)
            .err()
            .unwrap_or_else(|| panic!("{name}: loaded\n{src}"));
        let at = quoted.len() - 2;
        assert_eq!(
            got,
            LibertyError::UnknownName {
                text: quoted[1..=at].to_owned(),
                span: self::quoted(src, quoted, 0, 0..at).unwrap(),
            },
            "{name}:\n{src}"
        );
    }
    assert_eq!(cases.len(), 14, "every case above ran");
}

#[test]
fn an_undeclared_member_displays_like_a_compiler_diagnostic() -> R<()> {
    let src = beyond("A[2]");
    let error = load(&src).expect_err("the bus has the members 0 and 1 only");
    let at = quoted(&src, "\"A[2]\"", 0, 0..4)?;
    assert_eq!(
        error.to_string(),
        format!(
            "{}: \"A[2]\" names no pin or state variable of the cell",
            at.start
        )
    );
    assert_eq!(error.span(), at);
    assert!(std::error::Error::source(&error).is_none());
    Ok(())
}

#[test]
fn each_timing_sense_is_written_and_read_by_one_name() {
    for (sense, name) in [
        (TimingSense::PositiveUnate, "positive_unate"),
        (TimingSense::NegativeUnate, "negative_unate"),
        (TimingSense::NonUnate, "non_unate"),
    ] {
        assert_eq!(sense.name(), name);
        assert_eq!(TimingSense::from_name(name), Some(sense));
    }
}
