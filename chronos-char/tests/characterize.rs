use chronos::liberty::{parse, Cell, Item, Library, Table, TimingSense};
use chronos::sta::Transition::{Fall, Rise};
use chronos_char::{
    characterize, Corner, Error, Measurement, SetupHold, Simulator, Stimulus, Sweep,
};

const LIB: &str = r#"
library (demo) {
    time_unit : "1ns"; capacitive_load_unit (1, pf);
    voltage_unit : "1V"; current_unit : "1mA";
    pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
    input_threshold_pct_rise : 45;
    input_threshold_pct_fall : 55;
    output_threshold_pct_rise : 40;
    output_threshold_pct_fall : 48;
    slew_lower_threshold_pct_rise : 20;
    slew_upper_threshold_pct_rise : 80;
    slew_lower_threshold_pct_fall : 75;
    slew_upper_threshold_pct_fall : 25;
    slew_derate_from_library : 0.75;
    cell (XOR2) {
        pin (A) { direction : input; }
        pin (B) { direction : input; }
        pin (Y) { direction : output; function : "A ^ B"; }
    }
}"#;

const GRID: Sweep = Sweep {
    corner: Corner {
        voltage: 2.0,
        temperature: -10.0,
    },
    slews_ps: &[8.0, 16.0],
    loads_ff: &[2.0, 5.0, 9.0],
    setup_hold: SetupHold::DEFAULT,
};

struct Fake;

impl Simulator for Fake {
    fn simulate(
        &self,
        cell: &Cell,
        corner: Corner,
        points: &[Stimulus],
    ) -> Result<Vec<Measurement>, Error> {
        assert_eq!(cell.name, "XOR2");
        assert_eq!(corner, GRID.corner);
        Ok(points
            .iter()
            .map(|p| {
                let (input_v, scale) = match p.input_edge {
                    Rise => (0.9, 1.25),
                    Fall => (1.1, 1.5),
                };
                assert_eq!(p.input_v, input_v);
                let (output_v, from, to, base) = match p.output_edge {
                    Rise => (0.8, 0.4, 1.6, 100.0),
                    Fall => (0.96, 1.5, 0.5, 200.0),
                };
                assert_eq!(
                    (p.output_v, p.slew_from_v, p.slew_to_v),
                    (output_v, from, to)
                );
                assert_eq!(p.output, "Y");
                let slew = p.ramp_ps / scale;
                assert!(GRID.slews_ps.contains(&slew));
                let inverted = !p.high.is_empty();
                assert_eq!(p.input_edge != p.output_edge, inverted);
                // The slower state switches with the load. Its slew is smaller.
                let worst = inverted == (p.load_ff > 3.0);
                let value = base + slew + p.load_ff;
                Measurement {
                    delay_ps: if worst { value } else { value - 10.0 },
                    slew_ps: if worst { value * 0.75 / 2.0 } else { value },
                    charge_fc: if p.input == "A" { -5.0 } else { 8.0 },
                }
            })
            .collect())
    }
}

#[test]
fn round_trip_all_points_and_metadata() {
    let text = characterize(LIB, &GRID, &Fake).unwrap();
    assert_eq!(text, characterize(LIB, &GRID, &Fake).unwrap());
    let ast = parse(&text).unwrap();
    let lib = Library::from_ast(&ast).unwrap();
    let original = Library::from_ast(&parse(LIB).unwrap()).unwrap();
    assert_eq!(lib.slew_thresholds, original.slew_thresholds);
    let [Item::Group(root)] = &ast.items[..] else {
        panic!()
    };
    for (name, expected) in [
        ("nom_voltage", 2.0),
        ("nom_temperature", -10.0),
        ("input_threshold_pct_rise", 45.0),
        ("input_threshold_pct_fall", 55.0),
        ("output_threshold_pct_rise", 40.0),
        ("output_threshold_pct_fall", 48.0),
    ] {
        assert!(
            root.items.iter().any(|item| matches!(item,
                Item::Attr(a) if a.name == name && a.value.unquoted().parse::<f64>() == Ok(expected)
            )),
            "{name}"
        );
    }
    let cell = lib.cell("XOR2").unwrap();
    assert_eq!(cell.pin("A").unwrap().capacitance, Some(2.5));
    assert_eq!(cell.pin("B").unwrap().capacitance, Some(4.0));
    let y = cell.pin("Y").unwrap();
    assert_eq!(y.function, original.cells[0].pins[2].function);
    assert_eq!(y.timing.len(), 2);
    for (arc, input) in y.timing.iter().zip(["A", "B"]) {
        assert_eq!(arc.related_pin.as_deref(), Some(input));
        assert_eq!(arc.timing_sense, Some(TimingSense::NonUnate));
        for (table, base, factor) in [
            (&arc.cell_rise, 100.0, 1.0),
            (&arc.cell_fall, 200.0, 1.0),
            (&arc.rise_transition, 100.0, 0.5),
            (&arc.fall_transition, 200.0, 0.5),
        ] {
            let Some(Table::Two { table, .. }) = table else {
                panic!()
            };
            assert_eq!(table.axis1(), GRID.slews_ps);
            assert_eq!(table.axis2(), GRID.loads_ff);
            assert_eq!(
                table.values(),
                [10.0, 13.0, 17.0, 18.0, 21.0, 25.0].map(|x| (x + base) * factor)
            );
        }
    }
}

struct Fixed(Option<Measurement>);

impl Simulator for Fixed {
    fn simulate(
        &self,
        _: &Cell,
        _: Corner,
        points: &[Stimulus],
    ) -> Result<Vec<Measurement>, Error> {
        Ok(match self.0 {
            Some(value) => vec![value; points.len()],
            None => Vec::new(),
        })
    }
}

#[test]
fn tiny_load_and_measurements_round_trip() {
    let sweep = Sweep {
        slews_ps: &[4.0, 16.0],
        loads_ff: &[1e-300, 1.0],
        ..GRID
    };
    let measured = Measurement {
        delay_ps: -1e-300,
        slew_ps: 1e-300,
        charge_fc: 2e-300,
    };
    let text = characterize(
        include_str!("data/demo.lib"),
        &sweep,
        &Fixed(Some(measured)),
    )
    .unwrap();
    let library = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let cell = library.cell("INV").unwrap();
    assert_eq!(cell.pin("A").unwrap().capacitance, Some(1e-300));
    let arc = &cell.pin("Y").unwrap().timing[0];
    for (table, expected) in [
        (&arc.cell_rise, measured.delay_ps),
        (&arc.rise_transition, measured.slew_ps),
    ] {
        let Some(Table::Two { table, .. }) = table else {
            panic!("missing 2D table")
        };
        assert_eq!(table.axis1(), sweep.slews_ps);
        assert_eq!(table.axis2(), sweep.loads_ff);
        assert_eq!(table.values(), [expected; 4]);
    }
}

#[test]
fn unused_input_and_invalid_grids_are_errors() {
    assert!(
        matches!(characterize(&LIB.replace("A ^ B", "A"), &GRID, &Fake),
        Err(Error::UnusedInput {pin, ..}) if pin == "B")
    );
    for loads_ff in [&[1.0][..], &[1.0, 1.0], &[-1.0, 2.0], &[0.0, f64::NAN]] {
        assert!(matches!(
            characterize(LIB, &Sweep { loads_ff, ..GRID }, &Fake),
            Err(Error::Invalid(_))
        ));
    }
    for bad in ["100", "-2", "NaN", "bogus"] {
        assert!(matches!(
            characterize(&LIB.replace("45", bad), &GRID, &Fake),
            Err(Error::Invalid(_))
        ));
    }
}

#[test]
fn missing_and_nonfinite_measurements_never_make_tables() {
    let invalid = Measurement {
        delay_ps: f64::NAN,
        slew_ps: 1.0,
        charge_fc: 0.0,
    };
    for broken in [Fixed(Some(invalid)), Fixed(None)] {
        assert!(matches!(
            characterize(LIB, &GRID, &broken),
            Err(Error::Measurement(_))
        ));
    }
}

#[test]
fn unsupported_cells_cannot_silently_lose_functionality() {
    for invalid in [
        LIB.replace("A ^ B", "Y"),
        LIB.replace("A ^ B", "0"),
        LIB.replace("pin (Y)", "statetable (A, Q) {} pin (Y)"),
        LIB.replace(
            "direction : output;",
            "direction : output; three_state : \"B\";",
        ),
        LIB.replace("pin (B)", "bus (D) {} pin (B)"),
    ] {
        assert!(characterize(&invalid, &GRID, &Fake).is_err());
    }
}
