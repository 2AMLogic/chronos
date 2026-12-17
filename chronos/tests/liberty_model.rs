//! The typed Liberty model, `chronos::liberty::Library`, against the Liberty
//! fixtures in `tests/fixtures/liberty` and against sources written here for
//! their errors.
//!
//! Every expected number is a decimal literal in the canonical unit,
//! picoseconds or femtofarads, compared for equality: the reader scales a
//! number by moving its decimal point, so nothing is lost on the way. Every
//! expected span is located by `span_of`, which counts lines and characters
//! from the start of the source on its own.

use std::error::Error;
use std::fs;
use std::path::Path;

use chronos::liberty::{
    parse, Direction, LibertyError, Library, Pin, Pos, Span, Table, TimingArc, TimingSense,
    TimingType, Variable,
};
use chronos::nldm::NldmError;

type R<T> = Result<T, Box<dyn Error>>;

const SYNTHETIC: &str = "synthetic_multi_cell_nldm.lib";
const IHP_EXCERPT: &str = "ihp_sg13g2_buf_1_excerpt.lib";
const ALTERNATE: &str = "synthetic_alternate_units.lib";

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

/// The 1-based line and column of a byte offset.
fn line_col(src: &str, offset: usize) -> (usize, usize) {
    let before = &src[..offset];
    let line = before.matches('\n').count() + 1;
    let last_line = before.rsplit_once('\n').map_or(before, |(_, last)| last);
    (line, last_line.chars().count() + 1)
}

fn pos_at(src: &str, offset: usize) -> Pos {
    let (line, col) = line_col(src, offset);
    Pos { line, col, offset }
}

/// The byte offset of the `n`th (0-based) occurrence of `text`.
fn offset_of(src: &str, text: &str, n: usize) -> R<usize> {
    src.match_indices(text)
        .map(|(offset, _)| offset)
        .nth(n)
        .ok_or_else(|| format!("no occurrence #{n} of {text:?}").into())
}

/// The span that covers exactly the `n`th occurrence of `text`.
fn span_of(src: &str, text: &str, n: usize) -> R<Span> {
    let start = offset_of(src, text, n)?;
    Ok(Span::new(
        pos_at(src, start),
        pos_at(src, start + text.len()),
    ))
}

/// The span of the whole of `src`.
fn whole(src: &str) -> Span {
    Span::new(Pos::START, pos_at(src, src.len()))
}

/// The axis and values of a one-dimensional table.
fn one(table: &Table) -> (&[f64], &[f64]) {
    match table {
        Table::One { table, .. } => (table.axis(), table.values()),
        Table::Two { .. } => panic!("expected a one-dimensional table"),
    }
}

/// Both axes and the values of a two-dimensional table.
fn two(table: &Table) -> (&[f64], &[f64], &[f64]) {
    match table {
        Table::Two { table, .. } => (table.axis1(), table.axis2(), table.values()),
        Table::One { .. } => panic!("expected a two-dimensional table"),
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
    assert_eq!(rise.variable_1(), Variable::InputNetTransition);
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
    assert_eq!(constraint.variable_1(), Variable::ConstrainedPinTransition);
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
        assert_eq!(table.variable_1(), Variable::InputNetTransition, "{name}");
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
    assert_eq!(rise.variable_1(), Variable::InputNetTransition);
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
    assert_eq!(fall.variable_1(), Variable::InputNetTransition);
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
    assert_eq!(constraint.variable_1(), Variable::ConstrainedPinTransition);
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
    for name in [SYNTHETIC, IHP_EXCERPT, ALTERNATE] {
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
