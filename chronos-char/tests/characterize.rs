use chronos::liberty::{parse, Cell, Expr, Item, Library, PowerTable, Table, TimingSense};
use chronos::sta::Transition::{Fall, Rise};
use chronos_char::{
    characterize, internal_energy, Corner, Error, Measurement, SetupHold, Simulator, Stimulus,
    Sweep,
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
                    supply_fc: supply(p),
                    rest_ps: REST_PS,
                }
            })
            .collect())
    }

    // Leakage grows with the inputs that are high: 1 nA, plus 2 nA for A
    // and 3 nA for B.
    fn leakage(&self, cell: &Cell, corner: Corner, states: &[&[&str]]) -> Result<Vec<f64>, Error> {
        assert_eq!(cell.name, "XOR2");
        assert_eq!(corner, GRID.corner);
        Ok(states
            .iter()
            .map(|high| {
                1e-9 * (1.0
                    + 2.0 * high.contains(&"A") as u8 as f64
                    + 3.0 * high.contains(&"B") as u8 as f64)
            })
            .collect())
    }
}

const REST_PS: [f64; 2] = [10.0, 500.0];

// A cell with 1 fF inside at the output, or 2 fF when B is high, charges it
// and the load from the supply on a rise and draws nothing on a fall.
fn supply(p: &Stimulus) -> f64 {
    let inside = if p.high.is_empty() { 1.0 } else { 2.0 };
    if p.output_edge == Rise {
        (inside + p.load_ff) * GRID.corner.voltage
    } else {
        0.0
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

    fn leakage(&self, _: &Cell, _: Corner, states: &[&[&str]]) -> Result<Vec<f64>, Error> {
        Ok(vec![0.0; states.len()])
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
        supply_fc: 0.0,
        rest_ps: [0.0; 2],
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
        supply_fc: 0.0,
        rest_ps: [0.0; 2],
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
        // A condition naming something other than the inputs, one that
        // never switches, and one that leaves no data arc.
        LIB.replace(
            "direction : output;",
            "direction : output; three_state : \"C\";",
        ),
        LIB.replace(
            "direction : output;",
            "direction : output; three_state : \"Y\";",
        ),
        LIB.replace(
            "direction : output;",
            "direction : output; three_state : \"0\";",
        ),
        LIB.replace("pin (B)", "bus (D) {} pin (B)"),
    ] {
        assert!(characterize(&invalid, &GRID, &Fake).is_err());
    }
}

// The values of a 2D power table of the sweep, in row-major order.
fn energy(table: &Option<PowerTable>) -> Vec<f64> {
    let Some(PowerTable::Table(Table::Two { table, .. })) = table else {
        panic!("missing 2D power table")
    };
    assert_eq!(table.axis1(), GRID.slews_ps);
    assert_eq!(table.axis2(), GRID.loads_ff);
    table.values().to_vec()
}

#[test]
fn leakage_groups_cover_every_input_state_and_read_back_in_watts() {
    let text = characterize(LIB, &GRID, &Fake).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let cell = lib.cell("XOR2").unwrap();
    // The largest state's leakage stands in when no condition holds.
    assert!((cell.cell_leakage_power.unwrap() - 12e-9).abs() < 1e-20);
    // One group per state, the first input the low bit: amperes times volts.
    let states = [
        ("!A&!B", [false, false], 1.0),
        ("A&!B", [true, false], 3.0),
        ("!A&B", [false, true], 4.0),
        ("A&B", [true, true], 6.0),
    ];
    assert_eq!(cell.leakage_power.len(), states.len());
    for (group, (when, [a, b], amperes)) in cell.leakage_power.iter().zip(states) {
        assert_eq!(group.when.as_deref(), Some(when));
        assert!(
            (group.value - amperes * 1e-9 * GRID.corner.voltage).abs() < 1e-20,
            "{}",
            group.value
        );
        assert_eq!(group.related_pg_pin, None);
        // The condition selects its own state and no other.
        let condition = Expr::parse(when).unwrap();
        for [ra, rb] in [[false, false], [true, false], [false, true], [true, true]] {
            let selected = condition.eval(&|name| Some(if name == "A" { ra } else { rb }));
            assert_eq!(selected, ra == a && rb == b, "{when} at A={ra} B={rb}");
        }
    }
}

#[test]
fn internal_power_is_supply_charge_less_load_and_leakage_per_edge() {
    let text = characterize(LIB, &GRID, &Fake).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let cell = lib.cell("XOR2").unwrap();
    assert_eq!(cell.pin("A").unwrap().internal_power.len(), 0);
    assert_eq!(cell.pin("B").unwrap().internal_power.len(), 0);
    let y = cell.pin("Y").unwrap();
    assert_eq!(y.internal_power.len(), 2);
    // The leakage of a rest, in fJ, for the amperes before and after it.
    let volts = GRID.corner.voltage;
    let rest = |before_na: f64, after_na: f64| {
        1000.0 * volts * (before_na * 1e-9 * REST_PS[0] + after_na * 1e-9 * REST_PS[1])
    };
    // Arc A: a rising output charges 2 fF inside with B high, a state that
    // enters from A high (3) and leaves A low (2), or 1 fF with B low (0
    // then 1); the larger energy wins. A falling output charges nothing, so
    // the state with the smaller leakage wins: B low, A returning from 1 to
    // 0. Arc B is the same with the inputs exchanged. A falling input
    // precedes a rising output, so its rest before the ramp is the state
    // with the input high.
    for (group, input, rise, fall) in [
        (
            &y.internal_power[0],
            "A",
            2.0 * volts * volts - rest(6.0, 4.0),
            -rest(3.0, 1.0),
        ),
        (
            &y.internal_power[1],
            "B",
            2.0 * volts * volts - rest(6.0, 3.0),
            -rest(4.0, 1.0),
        ),
    ] {
        assert_eq!(group.related_pin.as_deref(), Some(input));
        assert_eq!(group.when, None);
        assert!(group.power.is_none());
        // The load's energy left the rise, so no table depends on the load.
        for (table, expected) in [(&group.rise_power, rise), (&group.fall_power, fall)] {
            for value in energy(table) {
                assert!((value - expected).abs() < 1e-12, "{value} vs {expected}");
            }
        }
    }
    assert_eq!(y.internal_power[1].related_pin.as_deref(), Some("B"));
}

#[test]
fn internal_energy_sign_rules() {
    // A rise that drew nothing from the supply is negative: the load's
    // energy was not the cell's to begin with.
    assert_eq!(
        internal_energy(1.2, 0.0, [0.0; 2], 0.0, 0.0, true, 10.0),
        -10.0 * 1.2 * 1.2
    );
    // 25.2 fC is 21 fF at 1.2 V, 16 fF of it the load: 5 fF stay inside.
    assert!((internal_energy(1.2, 25.2, [0.0; 2], 0.0, 0.0, true, 16.0) - 7.2).abs() < 1e-12);
    // A fall returns the load's charge to ground, which costs nothing.
    assert_eq!(
        internal_energy(1.2, 0.0, [0.0; 2], 0.0, 0.0, false, 16.0),
        0.0
    );
    // The leakage of the two rests leaves the charge, in fJ.
    let rest = internal_energy(1.2, 0.0, [10.0, 500.0], 1e-9, 2e-9, false, 0.0);
    assert!((rest + 1000.0 * 1.2 * (1e-9 * 10.0 + 2e-9 * 500.0)).abs() < 1e-12);
    // Cut off at nothing: the leakage estimate can push either way.
    assert!(internal_energy(1.2, 0.0, [10.0, 500.0], 1e-9, 1e-9, false, 0.0) < 0.0);
}

#[test]
fn leakage_needs_a_simulator_that_measures_it() {
    struct Without;
    impl Simulator for Without {
        fn simulate(
            &self,
            _: &Cell,
            _: Corner,
            points: &[Stimulus],
        ) -> Result<Vec<Measurement>, Error> {
            Ok(vec![
                Measurement {
                    delay_ps: 1.0,
                    slew_ps: 1.0,
                    charge_fc: 1.0,
                    supply_fc: 0.0,
                    rest_ps: REST_PS,
                };
                points.len()
            ])
        }
    }
    assert!(matches!(
        characterize(LIB, &GRID, &Without),
        Err(Error::Simulation(s)) if s.contains("leakage")
    ));

    // Wrong count and a non-finite current are measurement errors.
    struct Broken(usize);
    impl Simulator for Broken {
        fn simulate(
            &self,
            _: &Cell,
            _: Corner,
            points: &[Stimulus],
        ) -> Result<Vec<Measurement>, Error> {
            Ok(vec![
                Measurement {
                    delay_ps: 1.0,
                    slew_ps: 1.0,
                    charge_fc: 1.0,
                    supply_fc: 1.0,
                    rest_ps: REST_PS,
                };
                points.len()
            ])
        }
        fn leakage(&self, _: &Cell, _: Corner, states: &[&[&str]]) -> Result<Vec<f64>, Error> {
            Ok(vec![f64::NAN; self.0.min(states.len())])
        }
    }
    for count in [0, 3, 4] {
        assert!(matches!(
            characterize(LIB, &GRID, &Broken(count)),
            Err(Error::Measurement(_))
        ));
    }
    for supply_fc in [f64::NAN, f64::INFINITY] {
        let broken = Fixed(Some(Measurement {
            delay_ps: 1.0,
            slew_ps: 1.0,
            charge_fc: 1.0,
            supply_fc,
            rest_ps: REST_PS,
        }));
        assert!(matches!(
            characterize(include_str!("data/demo.lib"), &GRID, &broken),
            Err(Error::Measurement(_))
        ));
    }
}
