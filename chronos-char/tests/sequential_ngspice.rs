//! Flip-flops built from ngspice's built-in MOS models with original
//! parameters, characterized live, with and without an asynchronous reset.
//! Each reported margin is confirmed by separate hand-written decks at one
//! resolution on either side of it.

mod common;

use chronos::liberty::{
    parse, Cell, Expr, InternalPower, Library, PowerTable, Table, TimingArc, TimingType,
};
use chronos::sta::Transition::{self, Fall, Rise};
use chronos_char::{
    characterize_with_report, internal_energy, Capture, Check, Corner, Error, Limits, Measurement,
    Ngspice, Outcome, Rest, SetupHold, Simulator, Stimulus, Sweep,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::time::Instant;

const SKELETON: &str = include_str!("data/flops.lib");
const LATE: &str = r#"
library (late) {
  time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
  current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
  cell (DFFLATE) {
    ff (IQ, IQN) { clocked_on : "CK"; next_state : "D"; }
    pin (CK) { direction : input; }
    pin (D) { direction : input; }
    pin (Q) { direction : output; function : "IQ"; }
  }
}"#;
const SOURCE: &str = ".include tests/data/models.sp\n.include tests/data/flops.sp";
const RESET_SKELETON: &str = include_str!("data/flops_reset.lib");
const RESET_SOURCE: &str = ".include tests/data/models.sp\n.include tests/data/flops_reset.sp";

const SETTINGS: SetupHold = SetupHold {
    limits: Limits {
        bracket_ps: [0.0, 32.0],
        limit_ps: 100.0,
        resolution_ps: 1.0,
    },
    degradation: 0.05,
    settled_ps: 250.0,
};

const SWEEP: Sweep = Sweep {
    corner: Corner {
        voltage: 1.2,
        temperature: 25.0,
    },
    slews_ps: &[8.0, 32.0],
    loads_ff: &[2.0, 8.0],
    setup_hold: SETTINGS,
};

/// One flip-flop with an asynchronous reset: its cell, its reset pin and
/// the rail the pin asserts, the clock edge that captures, the edge the pin
/// releases on, the level of Q while the reset holds, and its instance in
/// a hand-written deck.
struct ResetFlop {
    cell: &'static str,
    pin: &'static str,
    asserted: f64,
    rising: bool,
    release: Transition,
    reset_q_high: bool,
    instance: &'static str,
}

const RESET_FLOPS: [ResetFlop; 2] = [
    // A rising-edge flip-flop with an active-low clear.
    ResetFlop {
        cell: "DFFRN",
        pin: "RN",
        asserted: 0.0,
        rising: true,
        release: Rise,
        reset_q_high: false,
        instance: "X ck d rst q v 0 DFFRN",
    },
    // A falling-edge flip-flop with an active-high preset.
    ResetFlop {
        cell: "DFFNP",
        pin: "P",
        asserted: 1.2,
        rising: false,
        release: Fall,
        reset_q_high: true,
        instance: "X d ck rst q qn v 0 DFFNP",
    },
];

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
            eprintln!("skipping live flip-flop characterization test: ngspice absent from PATH");
            false
        }
        Err(e) => panic!("ngspice -v: {e}"),
    }
}

fn simulator() -> Ngspice<'static> {
    Ngspice {
        step_ps: 0.2,
        settle_ps: 150.0,
        ..Ngspice::new(SOURCE)
    }
}

// The skeleton states 10-90 % slews without a derate, so a full-swing ramp
// is the transition divided by 0.8.
fn ramp(slew: f64) -> f64 {
    slew / 0.8
}

fn value(table: &Option<Table>, x: f64, y: f64) -> f64 {
    let Some(Table::Two { table, .. }) = table else {
        panic!("missing 2D table")
    };
    table.eval(x, y)
}

fn check<'a>(lib: &'a Library, cell: &str, pin: &str, kind: TimingType) -> &'a TimingArc {
    lib.cell(cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .timing
        .iter()
        .find(|arc| arc.timing_type == Some(kind))
        .unwrap()
}

#[derive(Debug)]
struct Reading {
    delay_ps: Option<f64>,
    final_v: f64,
}

// A hand-written deck run on its own. Its timeline is the characterizer's
// in miniature: 50 % clock crossings at 100, 400 and 700 ps, the data
// settled 200 ps from the measured edge otherwise.
fn deck(
    cell: &str,
    rising: bool,
    setup: bool,
    data_rises: bool,
    margin: f64,
    (clock_ramp, data_ramp): (f64, f64),
    // The output load in fF and the run time past the last data ramp.
    (load_ff, tail_ps): (f64, f64),
) -> String {
    let settled = 200.0;
    let (first, second) = if setup {
        (700.0 - margin, 700.0 + settled)
    } else {
        (700.0 - settled, 700.0 + margin)
    };
    // The constrained transition leaves the first level of the data.
    let first_rises = if setup { data_rises } else { !data_rises };
    let (d0, d1) = if first_rises { (0.0, 1.2) } else { (1.2, 0.0) };
    let end = 1000.0 + data_ramp + tail_ps;
    let edge = |at: f64, from: f64, to: f64, ramp: f64| {
        format!("{}p {} {}p {}", at - ramp / 2.0, from, at + ramp / 2.0, to)
    };
    let (inactive, active) = if rising { (0.0, 1.2) } else { (1.2, 0.0) };
    let clock = [
        edge(100.0, inactive, active, clock_ramp),
        edge(400.0, active, inactive, clock_ramp),
        edge(700.0, inactive, active, clock_ramp),
    ]
    .join(" ");
    let data = [
        edge(first, d0, d1, data_ramp),
        edge(second, d1, d0, data_ramp),
    ]
    .join(" ");
    // Terminals in skeleton order, then supply and ground.
    let instance = match cell {
        "DFF" => "X ck d q v 0 DFF",
        "DFFN" => "X d ck q qn v 0 DFFN",
        _ => panic!("no hand-written instance for {cell}"),
    };
    let (clock_edge, output_edge) = (
        if rising { "rise" } else { "fall" },
        if d1 == 1.2 { "rise" } else { "fall" },
    );
    format!(
        "\
* hand-written capture check: {cell}, {} data {}, margin {margin} ps
.include models.sp
.include flops.sp
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
Vck ck 0 PWL(0 {inactive} {clock})
Vd d 0 PWL(0 {d0} {data})
{instance}
Cload q 0 {load_ff}f
.tran 0.2p {end}p 0 0.2p
.meas tran t_ck when v(ck)=0.6 {clock_edge}=2
.meas tran t_q when v(q)=0.6 {output_edge}=1 from=450p
.meas tran v_end find v(q) at={}p
.end
",
        if setup { "setup" } else { "hold" },
        if data_rises { "rising" } else { "falling" },
        end - 0.1
    )
}

fn run(deck: &str) -> Reading {
    let mut child = Command::new("ngspice")
        .args(["-n", "-b"])
        .current_dir("tests/data")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(deck.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{deck}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let log = String::from_utf8(output.stdout).unwrap();
    let reading = |name: &str| {
        log.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == name).then(|| value.trim().parse::<f64>().unwrap())
        })
    };
    Reading {
        delay_ps: reading("t_ck")
            .zip(reading("t_q"))
            .map(|(clock, output)| (output - clock) * 1e12),
        final_v: reading("v_end").expect("the final output voltage"),
    }
}

// The criterion of the characterizer, restated for the hand-written decks:
// the output ends at the level the constrained data transition sets, which
// a hold trial reaches through the opposite edge.
fn passes(reading: &Reading, q_high: bool, settled_ps: f64) -> bool {
    let rail = if q_high { 1.2 } else { 0.0 };
    (reading.final_v - rail).abs() <= 0.05 * 1.2
        && reading
            .delay_ps
            .is_some_and(|d| d - settled_ps <= 0.05 * settled_ps.abs())
}

// A hand-written reset check on its own. The clock crosses at 100, 400 and
// 700 ps as in `deck`; the data sits at the level opposite to the reset
// state; the reset pin is asserted until it releases, a settled 200 ps
// before the measured edge in the reference of recovery, a margin before it
// in a recovery trial and after it in a removal trial.
fn reset_deck(
    flop: &ResetFlop,
    recovery: bool,
    margin: f64,
    (clock_ramp, release_ramp): (f64, f64),
) -> String {
    let release_at = if recovery {
        700.0 - margin
    } else {
        700.0 + margin
    };
    let edge = |at: f64, from: f64, to: f64, ramp: f64| {
        format!("{}p {} {}p {}", at - ramp / 2.0, from, at + ramp / 2.0, to)
    };
    let (inactive, active) = if flop.rising { (0.0, 1.2) } else { (1.2, 0.0) };
    let clock = [
        edge(100.0, inactive, active, clock_ramp),
        edge(400.0, active, inactive, clock_ramp),
        edge(700.0, inactive, active, clock_ramp),
    ]
    .join(" ");
    // The data at the opposite of the reset state; Q takes the edge to it.
    let data = if flop.reset_q_high { 0.0 } else { 1.2 };
    let output_edge = if flop.reset_q_high { "fall" } else { "rise" };
    let clock_edge = if flop.rising { "rise" } else { "fall" };
    let released = 1.2 - flop.asserted;
    let end = 1000.0 + release_ramp + 300.0;
    format!(
        "\
* hand-written reset check: {}, {}, margin {margin} ps
.include models.sp
.include flops_reset.sp
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
Vck ck 0 PWL(0 {inactive} {clock})
Vd d 0 {data}
Vrst rst 0 PWL(0 {} {})
{}
Cload q 0 2f
.tran 0.2p {end}p 0 0.2p
.meas tran t_ck when v(ck)=0.6 {clock_edge}=2
.meas tran t_q when v(q)=0.6 {output_edge}=1 from=450p
.meas tran v_end find v(q) at={}p
.end
",
        flop.cell,
        if recovery { "recovery" } else { "removal" },
        flop.asserted,
        edge(release_at, flop.asserted, released, release_ramp),
        flop.instance,
        end - 0.1
    )
}

// The criterion of the characterizer for the reset checks, restated for
// the hand-written decks: the output ends at the rail given, within 5 % of
// the supply. A recovery trial passes at the level of the data, however
// late the capture, and a removal trial at the level of the reset state.
fn ends_at(reading: &Reading, q_high: bool) -> bool {
    let rail = if q_high { 1.2 } else { 0.0 };
    (reading.final_v - rail).abs() <= 0.05 * 1.2
}

#[test]
fn mos_flip_flops_capture_at_the_reported_margins() {
    if !installed() {
        return;
    }
    let started = std::time::Instant::now();
    let (text, report) = characterize_with_report(SKELETON, &SWEEP, &simulator()).unwrap();
    eprintln!(
        "characterized DFF and DFFN in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for (cell, rising, setup, hold, outputs) in [
        (
            "DFF",
            true,
            TimingType::SetupRising,
            TimingType::HoldRising,
            &["Q"][..],
        ),
        (
            "DFFN",
            false,
            TimingType::SetupFalling,
            TimingType::HoldFalling,
            &["Q", "QN"][..],
        ),
    ] {
        for pin in outputs {
            let arc = &lib.cell(cell).unwrap().pin(pin).unwrap().timing[0];
            assert_eq!(arc.related_pin.as_deref(), Some("CK"));
            assert_eq!(
                arc.timing_type,
                Some(if rising {
                    TimingType::RisingEdge
                } else {
                    TimingType::FallingEdge
                })
            );
            // A clock-to-output table of plausible, finite delays.
            for table in [
                &arc.cell_rise,
                &arc.cell_fall,
                &arc.rise_transition,
                &arc.fall_transition,
            ] {
                for &slew in SWEEP.slews_ps {
                    for &load in SWEEP.loads_ff {
                        assert!(
                            value(table, slew, load).is_finite() && value(table, slew, load) > 0.0
                        );
                    }
                }
            }
        }
        let d = lib.cell(cell).unwrap().pin("D").unwrap();
        assert!(d.capacitance.is_some_and(|c| c > 0.0));
        for (kind, is_setup) in [(setup, true), (hold, false)] {
            let group = check(&lib, cell, "D", kind);
            for (table, data_rises) in [
                (&group.rise_constraint, true),
                (&group.fall_constraint, false),
            ] {
                for &slew in SWEEP.slews_ps {
                    let reported = value(table, slew, slew);
                    let (clock_ramp, data_ramp) = (ramp(slew), ramp(slew));
                    let stimulus = |margin: f64| {
                        deck(
                            cell,
                            rising,
                            is_setup,
                            data_rises,
                            margin,
                            (clock_ramp, data_ramp),
                            (2.0, 300.0),
                        )
                    };
                    let q_high = if is_setup { data_rises } else { !data_rises };
                    let settled = run(&stimulus(200.0))
                        .delay_ps
                        .expect("the settled capture switches the output");
                    let above = run(&stimulus(reported + SETTINGS.limits.resolution_ps));
                    let below = run(&stimulus(reported - SETTINGS.limits.resolution_ps));
                    eprintln!(
                        "{cell} {} {}: {:.3} ps; settled {settled:.3} ps; +res delay {:?} final {:.3}; -res delay {:?} final {:.3}",
                        if is_setup { "setup" } else { "hold" },
                        if data_rises { "rise" } else { "fall" },
                        reported,
                        above.delay_ps, above.final_v, below.delay_ps, below.final_v
                    );
                    assert!(
                        passes(&above, q_high, settled),
                        "{cell}: capture at {reported} ps + resolution should pass: {:?} vs settled {settled}",
                        above
                    );
                    assert!(
                        !passes(&below, q_high, settled),
                        "{cell}: capture at {reported} ps - resolution should fail: {:?} vs settled {settled}",
                        below
                    );
                }
            }
        }
    }
    // Every table point reports its runs, and its margin is the one written.
    assert_eq!(
        report.searches.len(),
        2 * 4 * SWEEP.slews_ps.len() * SWEEP.slews_ps.len()
    );
    for s in &report.searches {
        let rising = s.cell == "DFF";
        let kind = match (s.check, rising) {
            (Check::Setup, true) => TimingType::SetupRising,
            (Check::Setup, false) => TimingType::SetupFalling,
            (Check::Hold, true) => TimingType::HoldRising,
            (Check::Hold, false) => TimingType::HoldFalling,
            (Check::Recovery | Check::Removal, _) => panic!("no reset pin to check"),
        };
        let group = check(&lib, &s.cell, "D", kind);
        let table = if s.edge == Rise {
            &group.rise_constraint
        } else {
            &group.fall_constraint
        };
        assert_eq!(s.margin_ps, value(table, s.clock_slew_ps, s.data_slew_ps));
        assert!((3..=20).contains(&s.runs), "{s:?}");
        eprintln!(
            "{}/{} {} {}: {:.3} ps in {} runs",
            s.cell, s.pin, s.check, s.edge, s.margin_ps, s.runs
        );
    }
    // The engine reads the library and checks a two-flop pipeline with it.
    common::pipeline(&lib, "DFF", true);
    common::pipeline(&lib, "DFFN", false);
}

#[test]
fn mos_flip_flops_recover_and_remove_at_the_reported_margins() {
    if !installed() {
        return;
    }
    let started = Instant::now();
    let simulator = Ngspice {
        step_ps: 0.2,
        settle_ps: 150.0,
        ..Ngspice::new(RESET_SOURCE)
    };
    let (text, report) = characterize_with_report(RESET_SKELETON, &SWEEP, &simulator).unwrap();
    eprintln!(
        "characterized DFFRN and DFFNP in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let resolution = SETTINGS.limits.resolution_ps;
    for flop in &RESET_FLOPS {
        let cell = lib.cell(flop.cell).unwrap();
        let clocked = if flop.rising {
            TimingType::RisingEdge
        } else {
            TimingType::FallingEdge
        };
        // Every input states a capacitance, Q its clock-to-output arc, and
        // D its setup and hold checks, as for a flip-flop without a reset.
        for pin in ["CK", "D", flop.pin] {
            assert!(cell.pin(pin).unwrap().capacitance.is_some_and(|c| c > 0.0));
        }
        assert_eq!(cell.pin("Q").unwrap().timing[0].timing_type, Some(clocked));
        let data_checks = match flop.rising {
            true => [TimingType::SetupRising, TimingType::HoldRising],
            false => [TimingType::SetupFalling, TimingType::HoldFalling],
        };
        for kind in data_checks {
            let group = check(&lib, flop.cell, "D", kind);
            assert_eq!(group.related_pin.as_deref(), Some("CK"));
            for table in [&group.rise_constraint, &group.fall_constraint] {
                for &clock_slew in SWEEP.slews_ps {
                    for &data_slew in SWEEP.slews_ps {
                        assert!(value(table, clock_slew, data_slew).is_finite());
                    }
                }
            }
        }
        // The reset pin states a recovery and a removal check against the
        // clock, each with the table of its release edge alone.
        let reset_checks = match flop.rising {
            true => [TimingType::RecoveryRising, TimingType::RemovalRising],
            false => [TimingType::RecoveryFalling, TimingType::RemovalFalling],
        };
        for (kind, recovery) in [(reset_checks[0], true), (reset_checks[1], false)] {
            let group = check(&lib, flop.cell, flop.pin, kind);
            assert_eq!(group.related_pin.as_deref(), Some("CK"));
            assert_eq!(
                (
                    group.rise_constraint.is_some(),
                    group.fall_constraint.is_some()
                ),
                (flop.release == Rise, flop.release == Fall),
                "{kind:?}"
            );
            let table = if flop.release == Rise {
                &group.rise_constraint
            } else {
                &group.fall_constraint
            };
            for &clock_slew in SWEEP.slews_ps {
                for &release_slew in SWEEP.slews_ps {
                    let reported = value(table, clock_slew, release_slew);
                    let stimulus = |margin: f64| {
                        run(&reset_deck(
                            flop,
                            recovery,
                            margin,
                            (ramp(clock_slew), ramp(release_slew)),
                        ))
                    };
                    let above = stimulus(reported + resolution);
                    let below = stimulus(reported - resolution);
                    let q_high = !flop.reset_q_high;
                    let edge = if flop.release == Rise { "rise" } else { "fall" };
                    if recovery {
                        let settled = stimulus(200.0)
                            .delay_ps
                            .expect("the settled release captures");
                        eprintln!(
                            "{} recovery {edge}: {:.3} ps; settled {settled:.3} ps; +res delay {:?} final {:.3}; -res delay {:?} final {:.3}",
                            flop.cell, reported, above.delay_ps, above.final_v, below.delay_ps, below.final_v
                        );
                        assert!(
                            ends_at(&above, q_high),
                            "{}: release at {reported} ps + resolution should capture: {:?}",
                            flop.cell,
                            above
                        );
                        assert!(
                            !ends_at(&below, q_high),
                            "{}: release at {reported} ps - resolution should not capture: {:?}",
                            flop.cell,
                            below
                        );
                    } else {
                        eprintln!(
                            "{} removal {edge}: {:.3} ps; +res delay {:?} final {:.3}; -res delay {:?} final {:.3}",
                            flop.cell, reported, above.delay_ps, above.final_v, below.delay_ps, below.final_v
                        );
                        assert!(
                            ends_at(&above, !q_high),
                            "{}: release at {reported} ps + resolution should keep the reset: {:?}",
                            flop.cell,
                            above
                        );
                        assert!(
                            !ends_at(&below, !q_high),
                            "{}: release at {reported} ps - resolution should capture: {:?}",
                            flop.cell,
                            below
                        );
                    }
                }
            }
        }
        // The engine reads the library and reports both checks on it.
        common::reset_checks(&lib, flop.cell, flop.pin, flop.rising, flop.release);
    }
    // Every table point reports its runs, and its margin is the one written:
    // per cell, setup and hold over two data edges and recovery and removal
    // over the one release edge, at every pair of slews.
    let points = SWEEP.slews_ps.len() * SWEEP.slews_ps.len();
    assert_eq!(report.searches.len(), RESET_FLOPS.len() * 6 * points);
    for s in &report.searches {
        let flop = RESET_FLOPS.iter().find(|f| f.cell == s.cell).unwrap();
        let kind = match (s.check, flop.rising) {
            (Check::Setup, true) => TimingType::SetupRising,
            (Check::Setup, false) => TimingType::SetupFalling,
            (Check::Hold, true) => TimingType::HoldRising,
            (Check::Hold, false) => TimingType::HoldFalling,
            (Check::Recovery, true) => TimingType::RecoveryRising,
            (Check::Recovery, false) => TimingType::RecoveryFalling,
            (Check::Removal, true) => TimingType::RemovalRising,
            (Check::Removal, false) => TimingType::RemovalFalling,
        };
        match s.check {
            Check::Recovery | Check::Removal => {
                assert_eq!(s.pin, flop.pin, "{s:?}");
                assert_eq!(s.edge, flop.release, "{s:?}");
            }
            Check::Setup | Check::Hold => assert_eq!(s.pin, "D"),
        }
        let group = check(&lib, &s.cell, &s.pin, kind);
        let table = if s.edge == Rise {
            &group.rise_constraint
        } else {
            &group.fall_constraint
        };
        assert_eq!(s.margin_ps, value(table, s.clock_slew_ps, s.data_slew_ps));
        assert!((3..=24).contains(&s.runs), "{s:?}");
        eprintln!(
            "{}/{} {} {}: {:.3} ps in {} runs",
            s.cell, s.pin, s.check, s.edge, s.margin_ps, s.runs
        );
    }
}

// A heavy load leaves the output still climbing when a run ends. A hold trial
// must be judged as late as its reference, however small its margin.
#[test]
fn loaded_output_hold_does_not_depend_on_the_margin() {
    if !installed() {
        return;
    }
    let sweep = Sweep {
        loads_ff: &[112.0, 116.0],
        ..SWEEP
    };
    // Long enough for the reference, and too short for a run that ended a
    // small margin after the edge instead of a settled margin after it.
    let simulator = Ngspice {
        settle_ps: 400.0,
        ..simulator()
    };
    // The DFF cell of the skeleton alone.
    let skeleton = format!("{}}}", SKELETON.split("  cell (DFFN)").next().unwrap());
    let (_, report) = characterize_with_report(&skeleton, &sweep, &simulator).unwrap();
    eprintln!(
        "{:?}",
        report
            .searches
            .iter()
            .map(|s| s.margin_ps)
            .collect::<Vec<_>>()
    );
    let point = report
        .searches
        .iter()
        .find(|s| {
            s.cell == "DFF"
                && s.check == Check::Hold
                && s.edge == Fall
                && s.clock_slew_ps == 8.0
                && s.data_slew_ps == 8.0
        })
        .expect("the falling-data hold point");
    // The hand-written decks end at the same time whatever the margin.
    let stimulus = |margin: f64| {
        run(&deck(
            "DFF",
            true,
            false,
            false,
            margin,
            (ramp(8.0), ramp(8.0)),
            (112.0, 600.0),
        ))
    };
    let settled = stimulus(200.0)
        .delay_ps
        .expect("the settled capture switches the output");
    let resolution = SETTINGS.limits.resolution_ps;
    let above = stimulus(point.margin_ps + resolution);
    let below = stimulus(point.margin_ps - resolution);
    eprintln!(
        "{} ps: {above:?} {below:?}, settled {settled}",
        point.margin_ps
    );
    assert!(passes(&above, true, settled), "{point:?}: {above:?}");
    assert!(!passes(&below, true, settled), "{point:?}: {below:?}");
}

#[test]
fn thresholds_outside_the_limit_are_errors_without_values() {
    if !installed() {
        return;
    }
    let skeleton = include_str!("data/flops_edges.lib");
    // A slow master: no setup margin up to the limit passes.
    let err = characterize_with_report(skeleton, &SWEEP, &simulator()).unwrap_err();
    assert!(
        matches!(
            &err,
            Error::NoBracket { cell, pin, check: Check::Setup, edge: Rise, clock_slew_ps, data_slew_ps, missing: chronos_char::search::Missing::Pass, limit_ps }
                if cell == "DFFSLOW" && pin == "D" && *clock_slew_ps == 8.0 && *data_slew_ps == 8.0 && *limit_ps == 100.0
        ),
        "{err}"
    );
    // A late internal clock: every setup margin down to the limit passes
    // because the data may move before the external edge and still be early
    // for the internal one.
    let err = characterize_with_report(LATE, &SWEEP, &simulator()).unwrap_err();
    assert!(
        matches!(
            &err,
            Error::NoBracket { cell, check: Check::Setup, missing: chronos_char::search::Missing::Fail, .. }
                if cell == "DFFLATE"
        ),
        "{err}"
    );
}

// The power of the flip-flops. Record what every capture and resting
// state read, to check each written value against the arithmetic of the
// rule independently of the writer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Deck {
    Trial,
    Hold,
    Step,
}

#[derive(Clone, Debug)]
struct PowerDeck {
    cell: String,
    output: String,
    /// The clock slew of the grid point, in ps.
    slew_ps: f64,
    load_ff: f64,
    /// The stored bit before the measured edge.
    stored: bool,
    deck: Deck,
    supply_fc: [f64; 2],
    rest_ps: [f64; 2],
}

#[derive(Clone, Debug)]
struct Resting {
    cell: String,
    clock_high: bool,
    data_high: bool,
    state_high: bool,
    amperes: f64,
}

struct PowerRecorded<'a> {
    backend: Ngspice<'a>,
    decks: RefCell<Vec<PowerDeck>>,
    resting: RefCell<Vec<Resting>>,
}

impl Simulator for PowerRecorded<'_> {
    fn validate_cells(&self, cells: &[Cell]) -> Result<(), Error> {
        self.backend.validate_cells(cells)
    }

    fn simulate(
        &self,
        cell: &Cell,
        corner: Corner,
        points: &[Stimulus<'_>],
    ) -> Result<Vec<Measurement>, Error> {
        self.backend.simulate(cell, corner, points)
    }

    fn capture(
        &self,
        cell: &Cell,
        corner: Corner,
        captures: &[Capture<'_>],
    ) -> Result<Vec<Outcome>, Error> {
        let outcomes = self.backend.capture(cell, corner, captures)?;
        for (c, o) in captures.iter().zip(&outcomes) {
            self.decks.borrow_mut().push(PowerDeck {
                cell: cell.name.clone(),
                output: c.output.to_owned(),
                // The skeleton states 10-90 % slews without a derate.
                slew_ps: c.clock_ramp_ps * 0.8,
                load_ff: c.load_ff,
                stored: c.data_high,
                deck: match c.data_at_ps {
                    None => Deck::Hold,
                    Some((_, None)) => Deck::Step,
                    Some((_, Some(_))) => Deck::Trial,
                },
                supply_fc: o.supply_fc,
                rest_ps: o.rest_ps,
            });
        }
        Ok(outcomes)
    }

    fn resting(&self, cell: &Cell, corner: Corner, states: &[Rest<'_>]) -> Result<Vec<f64>, Error> {
        let amperes = self.backend.resting(cell, corner, states)?;
        let mut resting = self.resting.borrow_mut();
        for (r, a) in states.iter().zip(&amperes) {
            resting.push(Resting {
                cell: cell.name.clone(),
                clock_high: r.clock_high,
                data_high: r.data_high,
                state_high: r.state_high,
                amperes: *a,
            });
        }
        Ok(amperes)
    }
}

impl PowerRecorded<'_> {
    /// The one hold or toggle deck of `cell` on `output` from the stored
    /// bit `stored` at a grid point.
    fn deck(
        &self,
        cell: &str,
        output: &str,
        deck: Deck,
        stored: bool,
        slew_ps: f64,
        load_ff: f64,
    ) -> PowerDeck {
        let decks = self.decks.borrow();
        let found: Vec<_> = decks
            .iter()
            .filter(|d| {
                d.cell == cell
                    && d.output == output
                    && d.deck == deck
                    && d.stored == stored
                    && d.slew_ps == slew_ps
                    && d.load_ff == load_ff
            })
            .cloned()
            .collect();
        assert_eq!(found.len(), 1, "one {deck:?} deck of {cell}/{output}");
        found[0].clone()
    }

    /// The current of a resting state of `cell`, in amperes.
    fn amperes(&self, cell: &str, clock_high: bool, data_high: bool, state_high: bool) -> f64 {
        let resting = self.resting.borrow();
        let found: Vec<_> = resting
            .iter()
            .filter(|r| {
                r.cell == cell
                    && r.clock_high == clock_high
                    && r.data_high == data_high
                    && r.state_high == state_high
            })
            .map(|r| r.amperes)
            .collect();
        assert_eq!(found.len(), 1, "one resting state of {cell}");
        found[0]
    }

    /// The energy of an edge by the rule the README states, in fJ: the
    /// supply charge times the supply, less the leakage of the rest that
    /// follows the edge, less the load of a rising output. `active` selects
    /// the measured edge, or the return edge before it.
    fn energy(&self, deck: &PowerDeck, active: bool, rising: bool) -> f64 {
        let volts = SWEEP.corner.voltage;
        // After the active edge the clock rests active and the data settled
        // at the bit it stores; after the return edge the clock rests
        // inactive with the data still at the stored bit.
        let (clock_high, bit) = if active {
            (
                true,
                match deck.deck {
                    Deck::Hold => deck.stored,
                    Deck::Step => !deck.stored,
                    Deck::Trial => panic!("a timing trial"),
                },
            )
        } else {
            (false, deck.stored)
        };
        let amperes = self.amperes(&deck.cell, clock_high, bit, bit);
        let index = usize::from(active);
        internal_energy(
            volts,
            deck.supply_fc[index],
            [0.0, deck.rest_ps[index]],
            0.0,
            amperes,
            rising,
            if active { deck.load_ff } else { 0.0 },
        )
    }
}

fn energy(table: &Option<PowerTable>, slew: f64, load: f64) -> f64 {
    table.as_ref().expect("a power table").eval(slew, load)
}

/// A hand-written deck of one clock cycle of the DFF: the clock captures
/// the bit opposite to the stored one at `active` ps and returns at
/// `active + 750` ps, with the data settled 250 ps before the capture. Its
/// timeline is the characterizer's: 400 ps past each edge's window.
fn cycle_deck(stored: bool, slew: f64, load_ff: f64) -> (String, Cycle) {
    let ramp_ps = ramp(slew);
    let (init, returned, active, back) = (100.0, 600.0, 1100.0, 1850.0);
    let end = back + 400.0;
    let edge = |at: f64, from: f64, to: f64| {
        format!(
            "{}p {} {}p {}",
            at - ramp_ps / 2.0,
            from,
            at + ramp_ps / 2.0,
            to
        )
    };
    let (d0, d1) = if stored { (1.2, 0.0) } else { (0.0, 1.2) };
    let deck = format!(
        "\
* hand-written cycle: DFF, capture from {stored}, {slew} ps, {load_ff} fF
.include models.sp
.include flops.sp
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
Vck ck 0 PWL(0 0 {} {} {} {})
Vd d 0 PWL(0 {d0} {})
X ck d q v 0 DFF
Cload q 0 {load_ff}f
.meas tran cycle INTEG i(Vdd) FROM={}p TO={end}p
.tran 0.2p {end}p 0 0.2p
.end
",
        edge(init, 0.0, 1.2),
        edge(returned, 1.2, 0.0),
        edge(active, 0.0, 1.2),
        edge(back, 1.2, 0.0),
        edge(active - 250.0, d0, d1),
        active - ramp_ps / 2.0,
    );
    (
        deck,
        Cycle {
            active_ps: active - ramp_ps / 2.0,
            back_ps: back + ramp_ps / 2.0,
            // The window of each edge runs 400 ps from its crossing.
            settled_ps: active + 400.0,
            end_ps: end,
        },
    )
}

struct Cycle {
    /// The time the integration starts: the capture's ramp start.
    active_ps: f64,
    /// The time the return ramp ends.
    back_ps: f64,
    /// The time the capture's output has settled: 400 ps after the edge.
    settled_ps: f64,
    end_ps: f64,
}

/// Run a hand-written deck and return the supply charge over its cycle, in
/// fC, positive when the cell consumes.
fn cycle_charge(deck: &str) -> f64 {
    let mut child = Command::new("ngspice")
        .args(["-n", "-b"])
        .current_dir("tests/data")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(deck.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{deck}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let log = String::from_utf8(output.stdout).unwrap();
    let reading = log.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "cycle").then(|| {
            value
                .split_whitespace()
                .next()
                .unwrap()
                .parse::<f64>()
                .unwrap()
        })
    });
    // The supply current is negative while the source delivers.
    -reading.expect("the cycle integral") * 1e15
}

/// The energy of an `internal_power` group of a pin selected by its
/// condition, `None` for the group without one.
fn group<'a>(lib: &'a Library, cell: &str, pin: &str, when: Option<&str>) -> &'a InternalPower {
    let found: Vec<_> = lib
        .cell(cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .internal_power
        .iter()
        .filter(|g| g.when.as_deref() == when)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "one group of {cell}/{pin} with when {when:?}"
    );
    found[0]
}

#[test]
fn mos_flip_flop_power_reads_back_and_a_cycle_matches_an_independent_deck() {
    if !installed() {
        return;
    }
    let started = Instant::now();
    let recorded = PowerRecorded {
        backend: simulator(),
        decks: RefCell::default(),
        resting: RefCell::default(),
    };
    let text = characterize_with_report(SKELETON, &SWEEP, &recorded)
        .unwrap()
        .0;
    eprintln!(
        "characterized DFF and DFFN with power in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let volts = SWEEP.corner.voltage;
    let close = |found: f64, expected: f64, what: String| {
        assert!(
            (found - expected).abs() < 1e-9,
            "{what}: {found} vs {expected} fJ"
        );
    };

    // Eight resting states per cell, each selected by exactly one condition
    // and holding the recorded current times the supply. The MOS cells leak
    // through gmin alone: picowatts.
    let mut amperes = BTreeMap::new();
    for cell in ["DFF", "DFFN"] {
        let pins = lib.cell(cell).unwrap();
        assert_eq!(pins.leakage_power.len(), 8);
        let mut largest = 0.0_f64;
        for ck in [false, true] {
            for d in [false, true] {
                for iq in [false, true] {
                    let mut selected = Vec::new();
                    for g in &pins.leakage_power {
                        let when = g.when.as_deref().expect("a condition");
                        let holds = Expr::parse(when).unwrap().eval(&|name: &str| {
                            Some(match name {
                                "CK" => ck,
                                "D" => d,
                                "IQ" => iq,
                                other => panic!("unexpected {other} in {when}"),
                            })
                        });
                        if holds {
                            selected.push(g.value);
                        }
                    }
                    let current = recorded.amperes(cell, ck, d, iq);
                    // Sixteen significant digits round-trip the written
                    // value to within an ulp or two.
                    assert_eq!(selected.len(), 1, "{cell} at CK={ck} D={d} IQ={iq}");
                    assert!(
                        (selected[0] - current * volts).abs() <= 1e-12 * (current * volts).abs(),
                        "{cell} at CK={ck} D={d} IQ={iq}: {} vs {}",
                        selected[0],
                        current * volts
                    );
                    assert!(
                        (1e-13..1e-10).contains(&(current * volts)),
                        "{cell}: {} W",
                        current * volts
                    );
                    amperes.insert((cell, ck, d, iq), current);
                    largest = largest.max(current * volts);
                }
            }
        }
        assert!((pins.cell_leakage_power.unwrap() - largest).abs() <= 1e-12 * largest);
    }

    // Every table entry is the rule applied to the recorded decks: on the
    // clock pin the energy of each edge while the output holds, per stored
    // bit and as their mean; on each output the capture beyond that hold,
    // on the edge the stored bit gives it, and a default rebased on the mean.
    for (cell, rising, outputs) in [("DFF", true, &["Q"][..]), ("DFFN", false, &["Q", "QN"][..])] {
        let first = outputs[0];
        let edges = |stored: bool, slew: f64, load: f64| {
            let deck = recorded.deck(cell, first, Deck::Hold, stored, slew, load);
            (
                recorded.energy(&deck, true, false),
                recorded.energy(&deck, false, false),
            )
        };
        for &slew in SWEEP.slews_ps {
            for &load in SWEEP.loads_ff {
                let [(h0, r0), (h1, r1)] = [edges(false, slew, load), edges(true, slew, load)];
                for (when, active, ret) in [
                    (None, (h0 + h1) / 2.0, (r0 + r1) / 2.0),
                    (Some("!IQ"), h0, r0),
                    (Some("IQ"), h1, r1),
                ] {
                    let g = group(&lib, cell, "CK", when);
                    assert_eq!(g.related_pin.as_deref(), Some("CK"));
                    let (rise, fall) = if rising { (active, ret) } else { (ret, active) };
                    close(
                        energy(&g.rise_power, slew, load),
                        rise,
                        format!("{cell}/CK {when:?} rise"),
                    );
                    close(
                        energy(&g.fall_power, slew, load),
                        fall,
                        format!("{cell}/CK {when:?} fall"),
                    );
                }
                for &output in outputs {
                    let inverting = output == "QN";
                    // A toggle from the stored bit rises an inverting output
                    // from 1 and a non-inverting one from 0.
                    let capture = |stored: bool| {
                        recorded.energy(
                            &recorded.deck(cell, output, Deck::Step, stored, slew, load),
                            true,
                            stored == inverting,
                        )
                    };
                    let mean_hold = (h0 + h1) / 2.0;
                    for (when, stored, hold) in [(Some("!IQ"), false, h0), (Some("IQ"), true, h1)] {
                        let g = group(&lib, cell, output, when);
                        assert_eq!(g.related_pin.as_deref(), Some("CK"));
                        let rises = stored == inverting;
                        let (table, other) = if rises {
                            (&g.rise_power, &g.fall_power)
                        } else {
                            (&g.fall_power, &g.rise_power)
                        };
                        assert!(other.is_none(), "{cell}/{output} {when:?}: one edge");
                        close(
                            energy(table, slew, load),
                            capture(stored) - hold,
                            format!("{cell}/{output} {when:?}"),
                        );
                    }
                    let g = group(&lib, cell, output, None);
                    close(
                        energy(&g.rise_power, slew, load),
                        capture(inverting) - mean_hold,
                        format!("{cell}/{output} default rise"),
                    );
                    close(
                        energy(&g.fall_power, slew, load),
                        capture(!inverting) - mean_hold,
                        format!("{cell}/{output} default fall"),
                    );
                }
            }
        }
    }

    // The load's share at two loads: a rising capture at 8 ps draws 6 fF
    // times V more charge from the supply at 8 fF than at 2 fF, and the
    // correction leaves the internal energy within a few percent, the
    // output stage's short-circuit current growing with its load.
    for (cell, output) in [("DFF", "Q"), ("DFFN", "QN")] {
        let from = output == "QN";
        let low = recorded.deck(cell, output, Deck::Step, from, 8.0, 2.0);
        let high = recorded.deck(cell, output, Deck::Step, from, 8.0, 8.0);
        let raw = |d: &PowerDeck| d.supply_fc[1] * volts;
        let expected = (8.0 - 2.0) * volts * volts;
        let (inside_low, inside_high) = (
            recorded.energy(&low, true, true),
            recorded.energy(&high, true, true),
        );
        eprintln!(
            "{cell}/{output} rising capture at 8 ps: raw {:.4} fJ at 2 fF and {:.4} fJ at 8 fF, \
             difference {:.4} fJ against C·V² {:.4} fJ; internal {:.4} and {:.4} fJ",
            raw(&low),
            raw(&high),
            raw(&high) - raw(&low),
            expected,
            inside_low,
            inside_high
        );
        assert!(
            ((raw(&high) - raw(&low) - expected) / expected).abs() < 0.05,
            "{cell}: {} vs {expected} fJ",
            raw(&high) - raw(&low)
        );
        assert!(
            ((inside_high - inside_low) / inside_low).abs() < 0.05,
            "{cell}: {inside_low} vs {inside_high} fJ"
        );
    }

    // A full clock cycle of DFF with a capture changing Q and a return
    // edge: the selected groups against an independent supply integral
    // over the same windows, less the leakage of the deck's rests and the
    // load's energy. The tolerance is 0.5 % of the integral: the return
    // edge after a falling capture reads up to 0.3 % below its value after
    // a hold, the history of the capture's relaxation; halving the
    // solver's step moved an edge integral by 0.02 %; and the leakage of
    // the rests is picowatts over a nanosecond.
    for &slew in SWEEP.slews_ps {
        for &load in SWEEP.loads_ff {
            for stored in [false, true] {
                let (deck, cycle) = cycle_deck(stored, slew, load);
                let charge = cycle_charge(&deck);
                let after = !stored;
                let leak =
                    |clock_high: bool| 1000.0 * volts * amperes[&("DFF", clock_high, after, after)];
                // The rests of the deck: after the capture's ramp, between
                // the edges and after the return ramp. The first two rest
                // with the clock active, the last with it inactive.
                // A rising capture charges the load from the supply; a
                // falling one returns its charge to ground.
                let load_energy = if after { load * volts * volts } else { 0.0 };
                let independent = charge * volts
                    - load_energy
                    - leak(true) * (cycle.settled_ps - (cycle.active_ps + ramp(slew)))
                    - leak(true) * (cycle.back_ps - cycle.settled_ps)
                    - leak(false) * (cycle.end_ps - cycle.back_ps);
                let when = if stored { "IQ" } else { "!IQ" };
                let after_when = if after { "IQ" } else { "!IQ" };
                let capture = group(&lib, "DFF", "Q", Some(when));
                let toggle = if stored {
                    energy(&capture.fall_power, slew, load)
                } else {
                    energy(&capture.rise_power, slew, load)
                };
                let tables = energy(&group(&lib, "DFF", "CK", Some(when)).rise_power, slew, load)
                    + toggle
                    + energy(
                        &group(&lib, "DFF", "CK", Some(after_when)).fall_power,
                        slew,
                        load,
                    );
                eprintln!(
                    "DFF cycle capturing {} at {slew} ps and {load} fF: tables {tables:.4} fJ, \
                     independent {independent:.4} fJ, difference {:+.4} fJ",
                    u8::from(after),
                    tables - independent
                );
                assert!(
                    (tables - independent).abs() <= 0.005 * independent.abs(),
                    "tables {tables} vs independent {independent} fJ"
                );
            }
        }
    }
}
