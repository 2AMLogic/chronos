mod common;

use chronos::liberty::{parse, Cell, Library, PowerTable, Table};
use chronos::sta::Transition;
use chronos_char::{
    characterize, Corner, Error, Measurement, Ngspice, Rest, SetupHold, Simulator, Stimulus, Sweep,
};
use std::cell::RefCell;
use std::process::Command;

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

fn energy(table: &Option<PowerTable>, slew: f64, load: f64) -> f64 {
    table.as_ref().expect("a power table").eval(slew, load)
}

#[test]
fn controlled_source_matches_ramp_response() {
    if !common::ngspice::installed("characterization") {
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
    if !common::ngspice::installed("characterization") {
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
    if !common::ngspice::installed("characterization") {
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
fn leakage_reads_the_operating_point_of_a_bsim4_cell() {
    if !common::ngspice::installed("characterization") {
        return;
    }
    let ast = parse(include_str!("data/demo.lib")).unwrap();
    let library = Library::from_ast(&ast).unwrap();
    let corner = Corner {
        voltage: 1.8,
        temperature: 25.0,
    };
    let source = ".include tests/data/leakage-inv.sp";
    let amperes = Ngspice::new(source)
        .leakage(library.cell("INV").unwrap(), corner, &[&[]])
        .unwrap()[0];
    let expected = -reading(&reference("leakage-inv.cir"), "i(vdd)");
    assert!(
        (amperes - expected).abs() <= 0.01 * expected,
        "{amperes} A vs the operating point's {expected} A"
    );
}

#[test]
fn leakage_of_a_resting_flip_flop_waits_for_its_stacked_nodes() {
    if !common::ngspice::installed("characterization") {
        return;
    }
    let ast = parse(include_str!("data/flops.lib")).unwrap();
    let library = Library::from_ast(&ast).unwrap();
    let corner = Corner {
        voltage: 1.8,
        temperature: 25.0,
    };
    let source = ".include tests/data/leakage-dff.sp";
    let state = Rest {
        clock: "CK",
        clock_edge: Transition::Rise,
        data: "D",
        clock_high: false,
        data_high: true,
        state_high: false,
        clock_ramp_ps: 20.0,
        data_ramp_ps: 20.0,
        resets: Vec::new(),
    };
    let amperes = Ngspice::new(source)
        .resting(library.cell("DFF").unwrap(), corner, &[state])
        .unwrap()[0];
    let expected = -reading(&reference("leakage-dff.cir"), "i(vdd)");
    // Read a few nanoseconds after the last edge, the stack still charges and
    // the current is many times this.
    assert!(
        (amperes - expected).abs() <= 0.1 * expected,
        "{amperes} A vs the operating point's {expected} A"
    );
}

#[test]
fn global_model_nodes_are_isolated_from_the_bench_and_other_stimuli() {
    if !common::ngspice::installed("characterization") {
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
    leakage: RefCell<Vec<Vec<f64>>>,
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

    fn leakage(&self, cell: &Cell, corner: Corner, states: &[&[&str]]) -> Result<Vec<f64>, Error> {
        let amperes = self.backend.leakage(cell, corner, states)?;
        self.leakage.borrow_mut().push(amperes.clone());
        Ok(amperes)
    }
}

// The energy a sample consumed inside, in fJ, by the rule the README
// states: the supply charge times the supply, less the leakage of the two
// rests, less the load on a rise. `state` masks the inputs that are high
// before the ramp and `flip` the input that switches; the first input is
// the low bit.
fn consumed(sample: &Measurement, amperes: &[f64], state: usize, flip: usize) -> f64 {
    let volts = GRID.corner.voltage;
    let [first, second] = sample.rest_ps;
    sample.supply_fc * volts
        - 1000.0 * volts * (amperes[state] * first + amperes[state ^ flip] * second)
}

fn check_readback(
    lib: &Library,
    sweep: &Sweep,
    measurements: &[Vec<Measurement>],
    leakage: &[Vec<f64>],
) {
    let arcs = [
        ("INV", "A", 0, 1),
        ("NAND2", "A", 2, 1),
        ("NAND2", "B", 1, 2),
    ];
    assert_eq!(measurements.len(), arcs.len());
    // INV and NAND2 each asked for their leakage once.
    let (inv_leak, nand_leak) = (&leakage[0], &leakage[1]);
    assert_eq!((inv_leak.len(), nand_leak.len()), (2, 4));
    for ((name, input, high, flip), samples) in arcs.into_iter().zip(measurements) {
        let amperes = if name == "INV" { inv_leak } else { nand_leak };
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
        // Every input state has its own leakage group, in mask order.
        let whens: Vec<_> = cell.leakage_power.iter().map(|g| g.when.clone()).collect();
        assert_eq!(
            whens,
            if name == "INV" {
                vec![Some("!A".into()), Some("A".into())]
            } else {
                vec![
                    Some("!A&!B".into()),
                    Some("A&!B".into()),
                    Some("!A&B".into()),
                    Some("A&B".into()),
                ]
            }
        );
        for (group, amperes) in cell.leakage_power.iter().zip(amperes) {
            // Sixteen significant digits round-trip the written
            // value to within an ulp or two.
            let watts = amperes * GRID.corner.voltage;
            assert!(
                (group.value - watts).abs() <= 1e-12 * watts.abs(),
                "{}: {} vs {watts}",
                group.when.as_deref().unwrap_or(""),
                group.value
            );
        }
        // One internal_power group per arc, with the energy of each sample.
        let output = cell.pin("Y").unwrap();
        assert_eq!(
            output.internal_power.len(),
            cell.pin("Y").unwrap().timing.len()
        );
        let power = output
            .internal_power
            .iter()
            .find(|p| p.related_pin.as_deref() == Some(input))
            .unwrap();
        let volts = GRID.corner.voltage;
        for (i, pair) in pairs.iter().enumerate() {
            let load = sweep.loads_ff[i % sweep.loads_ff.len()];
            // A falling input precedes the rising output.
            // A falling input precedes the rising output.
            let (
                Some(PowerTable::Table(Table::Two { table: rise, .. })),
                Some(PowerTable::Table(Table::Two { table: fall, .. })),
            ) = (&power.rise_power, &power.fall_power)
            else {
                panic!()
            };
            assert_eq!(
                rise.values()[i],
                consumed(&pair[0], amperes, high | flip, flip) - load * volts * volts
            );
            assert_eq!(fall.values()[i], consumed(&pair[1], amperes, high, flip));
        }
    }
}

#[test]
fn mos_tables_and_chain() {
    if !common::ngspice::installed("characterization") {
        return;
    }
    let sim = Recorded {
        backend: Ngspice::new(".include tests/data/models.sp\n.include tests/data/cells.sp"),
        arcs: RefCell::default(),
        leakage: RefCell::default(),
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
    check_readback(&lib, &grid, &sim.arcs.borrow(), &sim.leakage.borrow());
    compare_points(&lib);
    compare_chain(&lib);
}

const POWER: &str = include_str!("data/power.lib");
const POWER_SP: &str = ".include tests/data/power.sp";

const POWER_GRID: Sweep = Sweep {
    corner: GRID.corner,
    slews_ps: &[4.0, 16.0],
    loads_ff: &[0.0, 4.0, 16.0],
    setup_hold: SetupHold::DEFAULT,
};

#[test]
fn internal_energy_of_an_ideal_inverter_matches_its_closed_form() {
    if !common::ngspice::installed("characterization") {
        return;
    }
    let lib = Library::from_ast(
        &parse(&characterize(POWER, &POWER_GRID, &Ngspice::new(POWER_SP)).unwrap()).unwrap(),
    )
    .unwrap();
    let cell = lib.cell("SINV").unwrap();
    assert!((cell.pin("A").unwrap().capacitance.unwrap() - 2.0).abs() < 0.001);
    // The 10 fF inside the cell at 1.2 V take 14.4 fJ a cycle, all of it
    // on the rise; the load's energy is subtracted, so no table point
    // depends on the load.
    let inside = 10.0 * 1.2 * 1.2;
    let power = &cell.pin("Y").unwrap().internal_power[0];
    assert_eq!(power.related_pin.as_deref(), Some("A"));
    for &slew in POWER_GRID.slews_ps {
        for &load in POWER_GRID.loads_ff {
            let rise = energy(&power.rise_power, slew, load);
            let fall = energy(&power.fall_power, slew, load);
            eprintln!("slew {slew} ps, load {load} fF: rise {rise:.6} fJ, fall {fall:.3e} fJ");
            assert!(
                (rise + fall - inside).abs() <= 0.02 * inside,
                "slew {slew}, load {load}: {} fJ",
                rise + fall
            );
            assert!((rise - inside).abs() <= 0.02 * inside, "rise {rise} fJ");
            assert!(fall.abs() <= 0.02 * inside, "fall {fall} fJ");
        }
    }
    // Either state has one switch off: 1.2 V through 1 G ohm, 1.44 nW.
    let whens: Vec<_> = cell.leakage_power.iter().map(|g| g.when.clone()).collect();
    assert_eq!(whens, [Some("!A".into()), Some("A".into())]);
    for group in &cell.leakage_power {
        eprintln!(
            "leakage {}: {} W",
            group.when.as_deref().unwrap(),
            group.value
        );
        assert!(
            (group.value - 1.44e-9).abs() <= 0.02 * 1.44e-9,
            "{}",
            group.value
        );
    }
}

// What SNAND2 draws from a 1.2 V supply in the state (a, b): three gated
// resistors, then the output's pull-up and pull-down in series. A switch is
// 1 ohm when on and 1 G ohm when off; the pull-up is the two 1 k switches
// of the low inputs in parallel, the pull-down the 1 k switches of the high
// inputs in series.
fn leak_watts(a: bool, b: bool) -> f64 {
    let (volts, on, off) = (1.2, 1.0, 1e9);
    let ohms = |closed: bool| if closed { on } else { off };
    let watts = |resistance: f64| volts * volts / resistance;
    let parallel = |r1: f64, r2: f64| 1.0 / (1.0 / r1 + 1.0 / r2);
    let pull_up = |high: bool| if high { off } else { 1e3 };
    watts(10e3 + ohms(a))
        + watts(20e3 + ohms(b))
        + watts(40e3 + ohms(a) + ohms(b))
        + watts(parallel(pull_up(a), pull_up(b)) + ohms(a) + ohms(b))
}

#[test]
fn leakage_matches_the_resistive_paths_in_every_state() {
    if !common::ngspice::installed("characterization") {
        return;
    }
    let lib = Library::from_ast(
        &parse(&characterize(POWER, &POWER_GRID, &Ngspice::new(POWER_SP)).unwrap()).unwrap(),
    )
    .unwrap();
    let cell = lib.cell("SNAND2").unwrap();
    let states = [
        ("!A&!B", [false, false]),
        ("A&!B", [true, false]),
        ("!A&B", [false, true]),
        ("A&B", [true, true]),
    ];
    assert_eq!(cell.leakage_power.len(), states.len());
    for (group, (when, [a, b])) in cell.leakage_power.iter().zip(states) {
        assert_eq!(group.when.as_deref(), Some(when));
        let expected = leak_watts(a, b);
        eprintln!(
            "leakage {when}: {} W, closed form {expected} W",
            group.value
        );
        assert!(
            (group.value - expected).abs() <= 0.02 * expected,
            "{when}: {} vs {expected} W",
            group.value
        );
    }
    // The largest is the state with every path on.
    assert_eq!(cell.cell_leakage_power, Some(cell.leakage_power[3].value));
}

/// The `sta` executable as an external program: `OPENSTA_BIN`, else `sta`
/// on the search path.
fn opensta() -> Option<Command> {
    if let Some(bin) = std::env::var_os("OPENSTA_BIN").filter(|bin| !bin.is_empty()) {
        return Some(Command::new(bin));
    }
    let on_path = std::env::var_os("PATH").as_deref().and_then(|path| {
        std::env::split_paths(path)
            .map(|dir| dir.join("sta"))
            .find(|candidate| candidate.is_file())
    });
    on_path.map(Command::new)
}

#[test]
fn opensta_reads_the_power_groups_without_a_warning() {
    if !common::ngspice::installed("characterization") {
        return;
    }
    let Some(mut sta) = opensta() else {
        eprintln!("skipping: no sta executable; set OPENSTA_BIN");
        return;
    };
    let dir = std::env::temp_dir().join(format!("chronos-char-opensta-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let power = dir.join("power.lib");
    std::fs::write(
        &power,
        characterize(POWER, &POWER_GRID, &Ngspice::new(POWER_SP)).unwrap(),
    )
    .unwrap();
    let demo = dir.join("demo.lib");
    let mos = Ngspice::new(".include tests/data/models.sp\n.include tests/data/cells.sp");
    std::fs::write(
        &demo,
        characterize(include_str!("data/demo.lib"), &GRID, &mos).unwrap(),
    )
    .unwrap();
    let top = dir.join("top.v");
    std::fs::write(
        &top,
        "module top (a, y);\n  input a;\n  output y;\n  SINV u1 (.A(a), .Y(y));\nendmodule\n",
    )
    .unwrap();
    let tcl = dir.join("power.tcl");
    std::fs::write(&tcl, format!(
        "read_liberty {{{}}}\nread_liberty {{{}}}\nread_verilog {{{}}}\nlink_design top\nset_case_analysis 0 a\nreport_power\n",
        power.display(), demo.display(), top.display()
    )).unwrap();
    let output = sta
        .args(["-no_init", "-no_splash", "-exit"])
        .arg(&tcl)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!("{text}");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(output.status.success(), "{text}");
    // The program reports what it cannot read as a line beginning Warning
    // or Error, in either casing.
    for line in text.lines() {
        let line = line.trim_start();
        assert!(
            !line.to_ascii_lowercase().starts_with("warning")
                && !line.to_ascii_lowercase().starts_with("error")
                && !line.contains("[WARNING")
                && !line.contains("[ERROR"),
            "{line}"
        );
    }
    // With A held low it reports the `!A` group of SINV, 1.44 nW, in watts.
    let total = text
        .lines()
        .find(|line| line.starts_with("Total"))
        .expect("a Total row");
    let leakage: f64 = total
        .split_whitespace()
        .nth(3)
        .expect("the leakage column")
        .parse()
        .unwrap();
    eprintln!("OpenSTA leakage {leakage} W");
    assert!((leakage - 1.44e-9).abs() <= 0.02 * 1.44e-9, "{leakage} W");
}
