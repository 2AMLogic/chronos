//! Tri-state cells: the live ngspice tables against hand-written decks, and
//! the refusals that need no simulator.

mod common;

use chronos::liberty::{parse, Cell, Expr, LibertyError, Library, Table, TimingSense, TimingType};
use chronos::sta::Transition::{Fall, Rise};
use chronos_char::{
    characterize, Corner, Error, Held, Ngspice, Pull, SetupHold, Simulator, Stimulus, Sweep,
};
use std::process::Command;

const SKELETON: &str = include_str!("data/tristate.lib");
const SOURCE: &str = ".include tests/data/models.sp\n.include tests/data/tristate.sp";

const GRID: Sweep = Sweep {
    corner: Corner {
        voltage: 1.2,
        temperature: 25.0,
    },
    slews_ps: &[4.0, 16.0],
    loads_ff: &[1.0, 8.0],
    setup_hold: SetupHold::DEFAULT,
};

fn reading(log: &str, name: &str) -> f64 {
    for line in log.lines() {
        let mut words = line.split_whitespace();
        if words.next() == Some(name) && words.next() == Some("=") {
            return words.next().unwrap().parse::<f64>().unwrap();
        }
    }
    panic!("no {name} in {log}");
}

fn at(table: &Option<Table>) -> f64 {
    let Some(Table::Two { table, .. }) = table else {
        panic!("missing 2D table")
    };
    table.eval(16.0, 8.0)
}

#[test]
fn tristate_tables_match_hand_written_decks() {
    if !common::ngspice::installed("tri-state") {
        return;
    }
    let text = characterize(SKELETON, &GRID, &Ngspice::new(SOURCE)).unwrap();
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let log = common::ngspice::run(include_str!("data/tristate.cir"));
    let buffer = lib.cell("EBUF").unwrap();
    let released = ["q0_r", "q0_f", "q1_r", "q1_f"]
        .iter()
        .map(|name| reading(&log, name).abs() * 1e15 / 1.2)
        .fold(0.0, f64::max);
    let cap = buffer.pin("Y").unwrap().capacitance.unwrap();
    eprintln!("released capacitance: {cap} vs {released} fF");
    assert!((cap - released).abs() <= 0.02 * released);
    // The larger of the two held levels, at 1.2 V, in watts.
    let held = -reading(&log, "i_lo").min(reading(&log, "i_hi")) * 1.2;
    let group = &buffer.leakage_power[0];
    assert_eq!(group.when.as_deref(), Some("!A&!EN"));
    eprintln!("disabled leakage: {} vs {held} W", group.value);
    assert!((group.value - held).abs() <= 0.02 * held);
    // The hand decks share one time step and breakpoints of their own.
    // A release crosses its level on the pull's slow tail, where the step
    // shows most.
    let close = |table: &Option<Table>, name: &str| {
        let (got, expected) = (at(table), reading(&log, name) * 1e12);
        eprintln!("{name}: {got} vs {expected} ps");
        assert!((got - expected).abs() <= 0.5, "{name}: {got} vs {expected}");
    };

    for (name, control, prefix, on) in [
        ("EBUF", "EN", "e", TimingSense::PositiveUnate),
        ("EINV", "ENB", "i", TimingSense::NegativeUnate),
    ] {
        let cell = lib.cell(name).unwrap();
        let output = cell.pin("Y").unwrap();
        assert!(output.tristate);
        for pin in ["A", control] {
            assert!(cell.pin(pin).unwrap().capacitance.unwrap() > 0.0);
        }
        assert!(output.capacitance.unwrap() > 0.0);
        assert_eq!(cell.leakage_power.len(), 4);
        assert!(cell.leakage_power.iter().all(|g| g.value > 0.0));
        assert_eq!(output.timing.len(), 3);
        let arc = |timing_type| {
            output
                .timing
                .iter()
                .find(|arc| arc.timing_type == timing_type)
                .unwrap()
        };
        let data = arc(Some(TimingType::Combinational));
        assert_eq!(data.related_pin.as_deref(), Some("A"));
        if name == "EBUF" {
            close(&data.cell_rise, "d_r");
            close(&data.cell_fall, "d_f");
            close(&data.rise_transition, "s_r");
            close(&data.fall_transition, "s_f");
        }
        let enable = arc(Some(TimingType::ThreeStateEnable));
        assert_eq!(enable.related_pin.as_deref(), Some(control));
        assert_eq!(enable.timing_sense, Some(on));
        close(&enable.cell_rise, &format!("{prefix}en_r"));
        close(&enable.cell_fall, &format!("{prefix}en_f"));
        close(&enable.rise_transition, &format!("{prefix}es_r"));
        close(&enable.fall_transition, &format!("{prefix}es_f"));
        let disable = arc(Some(TimingType::ThreeStateDisable));
        assert_eq!(disable.related_pin.as_deref(), Some(control));
        assert_ne!(disable.timing_sense, Some(on));
        // The engine derives an unstated sense from the condition. The
        // stated one must agree: a disable follows the control's polarity
        // in the condition, and an enable opposes it.
        let (positive, negative) = polarities(output.three_state.as_ref().unwrap(), control);
        assert_ne!(positive, negative);
        let sense = |rises| {
            Some(if rises {
                TimingSense::PositiveUnate
            } else {
                TimingSense::NegativeUnate
            })
        };
        assert_eq!(disable.timing_sense, sense(positive));
        assert_eq!(enable.timing_sense, sense(negative));
        close(&disable.cell_rise, &format!("{prefix}dis_r"));
        close(&disable.cell_fall, &format!("{prefix}dis_f"));
        for table in [&disable.rise_transition, &disable.fall_transition] {
            assert_eq!(at(table), 0.0);
        }
    }
    for line in ["function : \"A\";", "three_state : \"!EN\";"] {
        assert!(text.contains(line), "{line}");
    }
}

/// Whether `pin` occurs plain and inverted in `expr`.
fn polarities(expr: &Expr, pin: &str) -> (bool, bool) {
    match expr {
        Expr::Var(name) => (name == pin, false),
        Expr::Not(inner) => {
            let (positive, negative) = polarities(inner, pin);
            (negative, positive)
        }
        Expr::And(terms) | Expr::Or(terms) => terms
            .iter()
            .map(|term| polarities(term, pin))
            .fold((false, false), |a, b| (a.0 || b.0, a.1 || b.1)),
        other => panic!("unexpected condition {other:?}"),
    }
}

fn skeleton_cell(name: &str) -> Cell {
    let lib = Library::from_ast(&parse(SKELETON).unwrap()).unwrap();
    lib.cell(name).unwrap().clone()
}

// The control edge couples a pulse past the release level picoseconds after
// it, long before the RC-delayed switch lets go around 1 ns.
const GLITCH: &str = "
.model gate sw(ron=250 roff=1e15 vt=0.6 vh=0)
.subckt EBUF A EN Y VDD VSS
Rctrl EN control 1k
Cctrl control VSS 100f
Sgate A Y control VSS gate
Cy Y VSS 100f
Bcouple coupling VSS V=(V(A)/1.2)*V(EN)+(1-V(A)/1.2)*(1.2-V(EN))
Cc coupling Y 30f
.ends EBUF
";

#[test]
fn a_recovered_excursion_is_not_a_release() {
    if !common::ngspice::installed("tri-state") {
        return;
    }
    let cell = skeleton_cell("EBUF");
    for (high, level) in [(&["A"][..], true), (&[][..], false)] {
        let release = Stimulus {
            input: "EN",
            output: "Y",
            high,
            high_apart: false,
            input_edge: Fall,
            output_edge: if level { Fall } else { Rise },
            ramp_ps: 5.0,
            load_ff: 1.0,
            pull: Some(Pull {
                to_supply: !level,
                release: true,
            }),
            also_loaded: &[],
            input_v: 0.6,
            output_v: if level { 1.08 } else { 0.12 },
            slew_from_v: 0.12,
            slew_to_v: 1.08,
        };
        let run = |settle_ps| {
            let ngspice = Ngspice {
                settle_ps,
                ..Ngspice::new(GLITCH)
            };
            ngspice.simulate(&cell, GRID.corner, std::slice::from_ref(&release))
        };
        let short = run(500.0);
        assert!(
            matches!(&short, Err(Error::Measurement(s)) if s.contains("not released")),
            "{level}: {short:?}"
        );
        let delay = run(2500.0).unwrap()[0].delay_ps;
        assert!(delay > 500.0, "{level}: {delay}");
    }
}

#[test]
fn leakage_is_not_released_capacitance() {
    if !common::ngspice::installed("tri-state") {
        return;
    }
    let cell = skeleton_cell("EBUF");
    let source = ".subckt EBUF A EN Y VDD VSS\nC1 Y VSS 2f\nR1 Y VSS 5meg\n.ends EBUF";
    let states = [false, true].map(|output_high| Held {
        output: "Y",
        high: vec![],
        output_high,
    });
    for settle_ps in [500.0, 2500.0] {
        let ngspice = Ngspice {
            settle_ps,
            ..Ngspice::new(source)
        };
        let charges = ngspice
            .held_charge(&cell, GRID.corner, 5.0, &states)
            .unwrap();
        for charge in charges {
            let cap = charge.abs() / 1.2;
            assert!((cap - 2.0).abs() <= 0.01, "{settle_ps}: {cap} fF");
        }
    }
}

#[test]
fn held_states_naming_the_wrong_pins_are_refused() {
    let cell = skeleton_cell("EBUF");
    let ngspice = Ngspice::new("");
    for (output, high) in [
        ("typo", vec![]),
        ("A", vec![]),
        ("Y", vec!["typo"]),
        ("Y", vec!["Y"]),
    ] {
        let states = [Held {
            output,
            high,
            output_high: true,
        }];
        for result in [
            ngspice.held_leakage(&cell, GRID.corner, &states),
            ngspice.held_charge(&cell, GRID.corner, 5.0, &states),
        ] {
            assert!(matches!(result, Err(Error::Invalid(_))), "{result:?}");
        }
    }
}

#[test]
fn a_pull_that_overpowers_the_driver_is_refused() {
    if !common::ngspice::installed("tri-state") {
        return;
    }
    let strong = Ngspice {
        pull_ohms: 100.0,
        ..Ngspice::new(SOURCE)
    };
    let result = characterize(SKELETON, &GRID, &strong);
    assert!(matches!(result, Err(Error::Measurement(_))), "{result:?}");
}

#[test]
fn sequential_three_state_cells_are_refused() {
    let ngspice = Ngspice::new("");
    let flop = include_str!("data/flops.lib").replacen(
        "function : \"IQ\";",
        "function : \"IQ\"; three_state : \"D\";",
        1,
    );
    let latch = include_str!("data/latch.lib").replacen(
        "function : \"IQ\";",
        "function : \"IQ\"; three_state : \"D\";",
        1,
    );
    for skeleton in [flop, latch] {
        assert!(skeleton.contains("three_state"));
        let result = characterize(&skeleton, &GRID, &ngspice);
        assert!(
            matches!(&result, Err(Error::Invalid(s)) if s.contains("three")),
            "{result:?}"
        );
    }
}

// The Liberty model resolves the names in a condition, so a name that is no
// pin of the cell is refused before the characterizer sees the cell.
#[test]
fn a_three_state_condition_of_an_unknown_name_is_refused() {
    let foreign = SKELETON.replace("\"!EN\"", "\"!OE\"");
    let result = characterize(&foreign, &GRID, &Ngspice::new(""));
    let Err(Error::Liberty(error)) = &result else {
        panic!("{result:?}");
    };
    assert!(
        matches!(&**error, LibertyError::UnknownName { text, .. } if text == "OE"),
        "{error:?}"
    );
}

// A name that is a pin but not an input passes the model.
#[test]
fn a_three_state_condition_of_an_output_is_refused() {
    let own = SKELETON.replace("\"!EN\"", "\"!Y\"");
    let result = characterize(&own, &GRID, &Ngspice::new(""));
    assert!(
        matches!(&result, Err(Error::Invalid(s)) if s.contains("three_state")),
        "{result:?}"
    );
}

#[test]
fn opensta_reads_a_tristate_library_without_a_warning() {
    if !common::ngspice::installed("tri-state") {
        return;
    }
    let bin = std::env::var_os("OPENSTA_BIN")
        .filter(|bin| !bin.is_empty())
        .unwrap_or_else(|| "sta".into());
    if let Err(e) = Command::new(&bin).arg("-version").output() {
        eprintln!("skipping: no sta executable ({e}); set OPENSTA_BIN");
        return;
    }
    let dir = std::env::temp_dir().join(format!("chronos-char-tristate-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let library = dir.join("tristate.lib");
    std::fs::write(
        &library,
        characterize(SKELETON, &GRID, &Ngspice::new(SOURCE)).unwrap(),
    )
    .unwrap();
    let tcl = dir.join("read.tcl");
    std::fs::write(&tcl, format!("read_liberty {{{}}}\n", library.display())).unwrap();
    let output = Command::new(bin)
        .args(["-no_init", "-no_splash", "-exit"])
        .arg(&tcl)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(output.status.success(), "{text}");
    let lower = text.to_ascii_lowercase();
    assert!(
        !lower.contains("warning") && !lower.contains("error"),
        "{text}"
    );
}
