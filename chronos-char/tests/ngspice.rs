use chronos::liberty::{parse, Cell, Library, Table};
use chronos_char::{
    characterize, Corner, Error, Measurement, Ngspice, SetupHold, Simulator, Stimulus, Sweep,
};
use std::cell::RefCell;
use std::process::Command;

fn installed() -> bool {
    match Command::new("ngspice").arg("-v").output() {
        Ok(result) => {
            assert!(result.status.success());
            eprintln!(
                "{}",
                String::from_utf8_lossy(&result.stdout)
                    .lines()
                    .find(|s| s.contains("ngspice-"))
                    .unwrap_or("ngspice")
            );
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skipping live characterization test: ngspice absent from PATH");
            false
        }
        Err(e) => panic!("ngspice -v: {e}"),
    }
}

const BUFFER: &str = r#"
library (rc) {
    time_unit : "1ps"; capacitive_load_unit (1, ff);
    voltage_unit : "1V"; current_unit : "1mA";
    pulling_resistance_unit : "1kohm"; leakage_power_unit : "1nW";
    input_threshold_pct_rise : 35;
    input_threshold_pct_fall : 55;
    output_threshold_pct_rise : 44;
    output_threshold_pct_fall : 62;
    slew_lower_threshold_pct_rise : 20;
    slew_upper_threshold_pct_rise : 80;
    slew_lower_threshold_pct_fall : 85;
    slew_upper_threshold_pct_fall : 15;
    slew_derate_from_library : 0.75;
    cell (BUF) {
        pin (A) { direction : input; }
        pin (Y) { direction : output; function : "A"; }
    }
}"#;

const RC: &str = "
.subckt BUF in out vdd vss
Cinput in vss 2.5f
Ecopy drive vss in vss 1
Rout drive out 1k
.ends BUF
";

const GRID: Sweep = Sweep {
    corner: Corner {
        voltage: 1.2,
        temperature: 25.0,
    },
    slews_ps: &[8.0, 28.0],
    loads_ff: &[5.0, 20.0, 40.0],
    setup_hold: SetupHold::DEFAULT,
};

// Fraction of the swing completed after a unit ramp. Solve tau*y' + y = x
// on the ramp, then let the remaining error decay exponentially. Bisection
// inverts this exact response on either side of the end of the ramp.
fn crossing(ramp: f64, tau: f64, fraction: f64) -> f64 {
    let during = |t: f64| (t + tau * (-t / tau).exp_m1()) / ramp;
    let mut lo = 0.0;
    let mut hi = ramp + 10.0 * tau;
    for _ in 0..60 {
        let t = (lo + hi) / 2.0;
        let y = if t < ramp {
            during(t)
        } else {
            1.0 - (1.0 - during(ramp)) * (-(t - ramp) / tau).exp()
        };
        if y < fraction {
            lo = t;
        } else {
            hi = t;
        }
    }
    hi
}

fn value(table: &Option<Table>, slew: f64, load: f64) -> f64 {
    let Some(Table::Two { table, .. }) = table else {
        panic!("missing 2D table")
    };
    table.eval(slew, load)
}

#[test]
fn controlled_source_matches_ramp_response() {
    if !installed() {
        return;
    }
    let sim = Ngspice {
        step_ps: 0.02,
        ..Ngspice::new(RC)
    };
    let text = characterize(BUFFER, &GRID, &sim).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let cell = lib.cell("BUF").unwrap();
    let cap = cell.pin("A").unwrap().capacitance.unwrap();
    assert!((cap - 2.5).abs() < 0.001, "Cin = {cap} fF");
    let arc = &cell.pin("Y").unwrap().timing[0];
    for &slew in GRID.slews_ps {
        for &load in GRID.loads_ff {
            // 1 kohm * load fF = load ps. Fall fractions are measured from VDD.
            for (delay, transition, input, output, low, high) in [
                (&arc.cell_rise, &arc.rise_transition, 0.35, 0.44, 0.20, 0.80),
                (&arc.cell_fall, &arc.fall_transition, 0.45, 0.38, 0.15, 0.85),
            ] {
                let ramp = slew * 0.75 / (high - low);
                let time = |fraction| crossing(ramp, load, fraction);
                // Budget one maximum step per crossing, plus 0.001 ps for
                // six significant digits at <100 ps. Undo the slew derate.
                let tolerance = 2.0 * sim.step_ps + 0.001;
                for (got, expected, limit) in [
                    (
                        value(delay, slew, load),
                        time(output) - input * ramp,
                        tolerance,
                    ),
                    (
                        value(transition, slew, load),
                        (time(high) - time(low)) / 0.75,
                        tolerance / 0.75,
                    ),
                ] {
                    assert!(
                        (got - expected).abs() <= limit,
                        "slew {slew}, load {load}: {got} vs {expected} ps"
                    );
                }
            }
        }
    }
}

#[test]
fn stuck_output_is_a_measurement_error() {
    if !installed() {
        return;
    }
    let stuck = RC.replace("in vss 1", "in vss 0");
    let result = characterize(BUFFER, &GRID, &Ngspice::new(&stuck));
    assert!(
        matches!(&result, Err(Error::Measurement(s)) if s.contains("BUF") && s.contains("Y")),
        "{result:?}"
    );
}

#[test]
fn ngspice_cell_names_must_be_distinct_ignoring_case() {
    let skeleton = include_str!("data/demo.lib").replace("NAND2", "inv");
    let err = characterize(&skeleton, &GRID, &Ngspice::new("")).unwrap_err();
    assert!(matches!(err, Error::AmbiguousSubcircuit(name) if name.eq_ignore_ascii_case("inv")));
}

#[test]
fn ignored_subcircuit_cannot_supply_buffer_measurements() {
    if !installed() {
        return;
    }
    let slow = ".include tests/data/slow-buffer.sp";
    let mut delays = Vec::new();
    for (source, expected_cap) in [(RC, 2.5), (slow, 5.0)] {
        let text = characterize(BUFFER, &GRID, &Ngspice::new(source)).unwrap();
        let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
        let cell = lib.cell("BUF").unwrap();
        let cap = cell.pin("A").unwrap().capacitance.unwrap();
        assert!((cap - expected_cap).abs() < 0.001, "Cin = {cap} fF");
        let arc = &cell.pin("Y").unwrap().timing[0];
        delays.push(value(&arc.cell_rise, 8.0, 20.0));
    }
    assert!(delays[1] > delays[0] + 1.0, "{delays:?}");

    let definitions = format!("{RC}\n{slow}");
    let err = characterize(BUFFER, &GRID, &Ngspice::new(&definitions))
        .expect_err("ngspice ignored the second buffer definition");
    assert!(matches!(err, Error::AmbiguousSubcircuit(name) if name.eq_ignore_ascii_case("buf")));
}

fn reference(deck: &str) -> String {
    let result = Command::new("ngspice")
        .args(["-n", "-b", deck])
        .current_dir("tests/data")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{deck}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

fn reading(log: &str, name: &str) -> f64 {
    for line in log.lines() {
        let mut words = line.split_whitespace();
        if words.next() == Some(name) && words.next() == Some("=") {
            return words.next().unwrap().parse::<f64>().unwrap();
        }
    }
    panic!("no {name} in {log}");
}

fn ps(log: &str, name: &str) -> f64 {
    reading(log, name) * 1e12
}

#[test]
fn global_model_nodes_are_isolated_from_the_bench_and_other_stimuli() {
    if !installed() {
        return;
    }
    let grid = Sweep {
        corner: GRID.corner,
        slews_ps: &[4.0, 16.0],
        loads_ff: &[4.0, 8.0],
        setup_hold: SetupHold::DEFAULT,
    };
    let skeleton = include_str!("data/global-buffer.lib");
    let log = reference("global-buffer.cir");
    let expected_cap = reading(&log, "q_r").abs() * 1e15 / grid.corner.voltage;
    for global in [
        "substrate",
        "in",
        "supply",
        "out",
        "unused2",
        "ChRoNoS_In",
        "ChRoNoS__UnUsEd2",
    ] {
        // This spelling collides with the initial prefix and is visible only
        // after ngspice expands the include.
        let source = if global == "ChRoNoS_In" {
            ".include tests/data/global-buffer.sp".to_owned()
        } else {
            include_str!("data/global-buffer.sp").replace("ChRoNoS_In", global)
        };
        let text = characterize(skeleton, &grid, &Ngspice::new(&source)).unwrap();
        let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
        let cell = lib.cell("BUF").unwrap();
        let cap = cell.pin("A").unwrap().capacitance.unwrap();
        assert!(
            (cap - expected_cap).abs() < 0.001,
            "{global}: {cap} vs {expected_cap} fF"
        );
        let arc = &cell.pin("Y").unwrap().timing[0];
        for (table, name) in [
            (&arc.cell_rise, "d_r"),
            (&arc.cell_fall, "d_f"),
            (&arc.rise_transition, "s_r"),
            (&arc.fall_transition, "s_f"),
        ] {
            let actual = value(table, 4.0, 4.0);
            let expected = ps(&log, name);
            assert!(
                (actual - expected).abs() <= 0.1,
                "{global} {name}: {actual} vs single instance {expected} ps"
            );
        }
    }
}

fn compare_points(lib: &Library) {
    // The hand decks use both edges of one pulse at 0.04 ps resolution.
    // Allow 0.1 ps per interval for different breakpoints and settling.
    const TOLERANCE: f64 = 0.1;
    for (cell, deck, points) in [
        (
            "INV",
            "inv.cir",
            [("A", 4.0, 1.0), ("A", 16.0, 8.0), ("A", 48.0, 16.0)],
        ),
        (
            "NAND2",
            "nand.cir",
            [("A", 16.0, 1.0), ("B", 4.0, 8.0), ("A", 48.0, 16.0)],
        ),
    ] {
        let output = lib.cell(cell).unwrap().pin("Y").unwrap();
        let log = reference(deck);
        for ((pin, slew, load), node) in points.into_iter().zip(['x', 'y', 'z']) {
            let arc = output
                .timing
                .iter()
                .find(|arc| arc.related_pin.as_deref() == Some(pin))
                .unwrap();
            for (table, suffix) in [
                (&arc.cell_rise, "d_r"),
                (&arc.cell_fall, "d_f"),
                (&arc.rise_transition, "s_r"),
                (&arc.fall_transition, "s_f"),
            ] {
                let actual = value(table, slew, load);
                let expected = ps(&log, &format!("{node}{suffix}"));
                assert!(
                    (actual - expected).abs() <= TOLERANCE,
                    "{cell}/{pin} {slew} ps, {load} fF, {suffix}: {actual} vs {expected} ps"
                );
            }
            // Negative control: substituting the opposite edge must fail
            // the very same tolerance at these points.
            let swapped = value(&arc.cell_fall, slew, load);
            assert!((swapped - ps(&log, &format!("{node}d_r"))).abs() > TOLERANCE);
        }
    }
}

fn compare_chain(lib: &Library) {
    use chronos::{netlist, sdc, sta};
    use sta::Transition::{Fall, Rise};
    let design = netlist::parse(
        "module chain (a, b, y);
        input a, b;
        output y;
        wire n1, n2;
        INV first (.A(a), .Y(n1));
        NAND2 middle (.A(n1), .B(b), .Y(n2));
        INV last (.A(n2), .Y(y));
        endmodule",
    )
    .unwrap();
    let netlist = netlist::link(&design.modules[0], lib).unwrap();
    // B is static high. Only a launches a transition.
    let constraints = sdc::parse(
        "create_clock -name vclk -period 500
        set_input_delay 0 -clock vclk [get_ports a]
        set_input_transition 16 [get_ports a]
        set_load -pin_load 8 [get_ports y]
        set_output_delay 0 -clock vclk [get_ports y]
        ",
        &netlist,
        lib,
    )
    .unwrap();
    let timing = sta::TimingConstraints::try_from(&constraints).unwrap();
    let result = sta::analyze(&netlist, &timing).unwrap();
    let log = reference("chain.cir");
    for (edge, name) in [(Rise, "out_r"), (Fall, "out_f")] {
        let path = result
            .paths
            .iter()
            .find(|p| p.points.last().unwrap().transition == edge)
            .unwrap();
        assert_eq!(path.startpoint, "a");
        let spice = ps(&log, name);
        let delta = path.arrival - spice;
        eprintln!(
            "{edge}: STA {:.5} ps, ngspice {spice:.5} ps, difference {delta:+.5} ps",
            path.arrival
        );
        // Regression limit for this chain only, rounded up from the
        // largest observed absolute difference of 2.441 ps.
        assert!(delta.abs() < 3.0);
    }
}

// These two cells have exactly one sensitizing state per arc and a unit
// derate. Retain each simulator response to check every printed value
// independently of the writer, including points outside the hand decks.
struct Recorded<'a> {
    backend: Ngspice<'a>,
    arcs: RefCell<Vec<Vec<Measurement>>>,
}

impl Simulator for Recorded<'_> {
    fn validate_cells(&self, cells: &[Cell]) -> Result<(), Error> {
        self.backend.validate_cells(cells)
    }

    fn simulate(
        &self,
        cell: &Cell,
        corner: Corner,
        points: &[Stimulus],
    ) -> Result<Vec<Measurement>, Error> {
        let values = self.backend.simulate(cell, corner, points)?;
        self.arcs.borrow_mut().push(values.clone());
        Ok(values)
    }
}

fn check_readback(lib: &Library, sweep: &Sweep, measurements: &[Vec<Measurement>]) {
    let arcs = [("INV", "A"), ("NAND2", "A"), ("NAND2", "B")];
    assert_eq!(measurements.len(), arcs.len());
    for ((name, input), samples) in arcs.into_iter().zip(measurements) {
        let cell = lib.cell(name).unwrap();
        let arc = cell
            .pin("Y")
            .unwrap()
            .timing
            .iter()
            .find(|arc| arc.related_pin.as_deref() == Some(input))
            .unwrap();
        let cap = samples
            .iter()
            .map(|m| m.charge_fc.abs())
            .reduce(f64::max)
            .unwrap()
            / sweep.corner.voltage;
        assert_eq!(cell.pin(input).unwrap().capacitance, Some(cap));
        let (pairs, rest) = samples.as_chunks::<2>();
        assert!(rest.is_empty());
        assert_eq!(pairs.len(), sweep.slews_ps.len() * sweep.loads_ff.len());
        for (edge, delay, slew) in [
            (0, &arc.cell_rise, &arc.rise_transition),
            (1, &arc.cell_fall, &arc.fall_transition),
        ] {
            let (Some(Table::Two { table: d, .. }), Some(Table::Two { table: s, .. })) =
                (delay, slew)
            else {
                panic!()
            };
            for (i, pair) in pairs.iter().enumerate() {
                assert_eq!(d.values()[i], pair[edge].delay_ps);
                assert_eq!(s.values()[i], pair[edge].slew_ps);
            }
        }
    }
}

#[test]
fn mos_tables_and_chain() {
    if !installed() {
        return;
    }
    let sim = Recorded {
        backend: Ngspice::new(".include tests/data/models.sp\n.include tests/data/cells.sp"),
        arcs: RefCell::default(),
    };
    let grid = Sweep {
        corner: GRID.corner,
        slews_ps: &[4.0, 16.0, 48.0, 96.0],
        loads_ff: &[1.0, 4.0, 8.0, 16.0],
        setup_hold: SetupHold::DEFAULT,
    };
    let skeleton = include_str!("data/demo.lib");
    let text = characterize(skeleton, &grid, &sim).unwrap();
    assert_eq!(text, characterize(skeleton, &grid, &sim.backend).unwrap());
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    check_readback(&lib, &grid, &sim.arcs.borrow());
    compare_points(&lib);
    compare_chain(&lib);
}
