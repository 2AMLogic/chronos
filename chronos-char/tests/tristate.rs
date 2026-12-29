//! Tri-state cells: the live ngspice tables against hand-written decks, and
//! the refusals that need no simulator.

mod common;

use chronos::liberty::{parse, Library, Table, TimingSense, TimingType};
use chronos_char::{characterize, Corner, Error, Ngspice, SetupHold, Sweep};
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
        close(&disable.cell_rise, &format!("{prefix}dis_r"));
        close(&disable.cell_fall, &format!("{prefix}dis_f"));
        assert!(disable.rise_transition.is_none() && disable.fall_transition.is_none());
    }
    for line in ["function : \"A\";", "three_state : \"!EN\";"] {
        assert!(text.contains(line), "{line}");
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
fn sequential_and_foreign_three_state_cells_are_refused() {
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
    let foreign = SKELETON.replace("\"!EN\"", "\"!OE\"");
    for skeleton in [flop, latch, foreign] {
        assert!(skeleton.contains("three_state"));
        let result = characterize(&skeleton, &GRID, &ngspice);
        assert!(
            matches!(&result, Err(Error::Invalid(s)) if s.contains("three")),
            "{result:?}"
        );
    }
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
