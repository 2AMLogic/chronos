//! Flip-flops built from ngspice's built-in MOS models with original
//! parameters, characterized live, with and without an asynchronous reset.
//! Each reported margin is confirmed by separate hand-written decks at one
//! resolution on either side of it, and each delay and transition from the
//! assertion of the reset against a hand-written deck of its own.

mod common;

use chronos::liberty::{parse, Library, Table, TimingArc, TimingSense, TimingType};
use chronos::sta::Transition::{self, Fall, Rise};
use chronos_char::{
    characterize, characterize_with_report, Assertion, Check, Corner, Error, Limits, Ngspice,
    SetupHold, Simulator, Sweep,
};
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
// The first reset flip-flop with the polarity of its clear reversed: the
// skeleton says RN clears while high, where the subcircuit clears while it
// is low.
const REVERSED_CLEAR: &str = r#"
library (reversed) {
  time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
  current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
  cell (DFFRN) {
    ff (IQ, IQN) { clocked_on : "CK"; next_state : "D"; clear : "RN"; }
    pin (CK) { direction : input; }
    pin (D) { direction : input; }
    pin (RN) { direction : input; }
    pin (Q) { direction : output; function : "IQ"; }
  }
}"#;
// A delay or transition from the characterizer's deck and one from a
// hand-written deck of the same assertion, in ps, may differ by this much.
const ASSERTION_TOLERANCE_PS: f64 = 0.1;

const CLEAR_ASSERTION: Assertion<'static> = Assertion {
    clock: "CK",
    data: "D",
    output: "Q",
    clock_edge: Rise,
    output_edge: Fall,
    clock_at_ps: [50.0, 300.0],
    data_high: true,
    pin: "RN",
    active_high: false,
    assert_at_ps: 825.0,
    ramp_ps: 10.0,
    horizon_ps: 830.0,
    clock_ramp_ps: 40.0,
    load_ff: 2.0,
    rise_v: 0.6,
    fall_v: 0.6,
    output_v: 0.6,
    slew_from_v: 1.08,
    slew_to_v: 0.12,
};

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
/// releases on, the level of Q while the reset holds, its instance in a
/// hand-written deck, and each output with the edge the assertion drives it
/// to.
struct ResetFlop {
    cell: &'static str,
    pin: &'static str,
    asserted: f64,
    rising: bool,
    release: Transition,
    reset_q_high: bool,
    instance: &'static str,
    outputs: &'static [(&'static str, Transition)],
}

impl ResetFlop {
    /// The edge on which its pin asserts: the other one to its release.
    fn assertion(&self) -> Transition {
        if self.release == Rise {
            Fall
        } else {
            Rise
        }
    }
}

const RESET_FLOPS: [ResetFlop; 2] = [
    // A rising-edge flip-flop with an active-low clear: Q falls.
    ResetFlop {
        cell: "DFFRN",
        pin: "RN",
        asserted: 0.0,
        rising: true,
        release: Rise,
        reset_q_high: false,
        instance: "X ck d rst q v 0 DFFRN",
        outputs: &[("Q", Fall)],
    },
    // A falling-edge flip-flop with an active-high preset: Q rises and the
    // inverting QN falls.
    ResetFlop {
        cell: "DFFNP",
        pin: "P",
        asserted: 1.2,
        rising: false,
        release: Fall,
        reset_q_high: true,
        instance: "X d ck rst q qn v 0 DFFNP",
        outputs: &[("Q", Rise), ("QN", Fall)],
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
    /// The transition between the deck's own slew thresholds, when both
    /// crossings were measured.
    slew_ps: Option<f64>,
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
    // A capture launches from the clock and an assertion from the reset pin.
    Reading {
        delay_ps: reading("t_ck")
            .or_else(|| reading("t_rst"))
            .zip(reading("t_q"))
            .map(|(input, output)| (output - input) * 1e12),
        slew_ps: reading("t_lo")
            .zip(reading("t_hi"))
            .map(|(lo, hi)| (hi - lo).abs() * 1e12),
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

// A hand-written assertion of the reset on its own. The clock captures at
// 100 ps and returns at 400 ps as in `deck`, with the slowest ramp of the
// grid; the data sits at the level opposite to the reset state, so the
// capture leaves the output opposite to its reset level. The reset pin
// rests inactive until its assertion, a ramp of `ramp_ps` centred on the
// crossing at 1000 ps, and holds asserted. `output` carries `load_ff`. The
// delay runs from the 50 % crossing of the assertion to that of the output
// edge, and the transition between the output's 10 % and 90 % crossings.
fn assertion_deck(
    flop: &ResetFlop,
    output: &str,
    output_edge: Transition,
    ramp_ps: f64,
    load_ff: f64,
) -> String {
    let edge = |at: f64, from: f64, to: f64, ramp: f64| {
        format!("{}p {} {}p {}", at - ramp / 2.0, from, at + ramp / 2.0, to)
    };
    let (inactive, active) = if flop.rising { (0.0, 1.2) } else { (1.2, 0.0) };
    let clock = [
        edge(100.0, inactive, active, ramp(32.0)),
        edge(400.0, active, inactive, ramp(32.0)),
    ]
    .join(" ");
    let data = if flop.reset_q_high { 0.0 } else { 1.2 };
    let released = 1.2 - flop.asserted;
    let assertion = if flop.assertion() == Rise {
        "rise"
    } else {
        "fall"
    };
    let driven = if output_edge == Rise { "rise" } else { "fall" };
    // The first and last crossings of the transition, in time order.
    let (lo, hi) = if output_edge == Rise {
        (0.12, 1.08)
    } else {
        (1.08, 0.12)
    };
    let node = output.to_lowercase();
    let start = 1000.0 - ramp_ps / 2.0;
    let end = 1000.0 + ramp_ps + 300.0;
    format!(
        "\
* hand-written assertion check: {}/{output} {driven}, ramp {ramp_ps} ps, load {load_ff} fF
.include models.sp
.include flops_reset.sp
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
Vck ck 0 PWL(0 {inactive} {clock})
Vd d 0 {data}
Vrst rst 0 PWL(0 {released} {})
{}
Cload {node} 0 {load_ff}f
.tran 0.2p {end}p 0 0.2p
.meas tran t_rst when v(rst)=0.6 {assertion}=1
.meas tran t_q when v({node})=0.6 {driven}=1 TD={start}p
.meas tran t_lo when v({node})={lo} {driven}=1 TD={start}p
.meas tran t_hi when v({node})={hi} {driven}=1 TD={start}p
.meas tran v_end find v({node}) at={}p
.end
",
        flop.cell,
        edge(1000.0, released, flop.asserted, ramp_ps),
        flop.instance,
        end - 0.1
    )
}

// The hand-written deck's delay and transition of one assertion.
fn asserted(
    flop: &ResetFlop,
    output: &str,
    output_edge: Transition,
    slew: f64,
    load_ff: f64,
) -> Reading {
    run(&assertion_deck(
        flop,
        output,
        output_edge,
        ramp(slew),
        load_ff,
    ))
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

// The delay and transition from the assertion of each reset pin, at every
// corner of the grid on every output, against a hand-written deck of the
// same circuit and initial state, and a path from the pin timed with the
// library. Each of the two must agree within `ASSERTION_TOLERANCE_PS`.
// Reproduce with ngspice on `PATH`, from the workspace root:
//
// ```sh
// cargo test -p chronos-char --test sequential_ngspice mos_reset_flip_flops_assert -- --nocapture
// ```
//
// The record for ngspice-47 on an Intel Xeon Platinum 8488C (x86-64
// Linux) is in the crate README: the largest difference over the twelve
// corners is 0.028 ps.
#[test]
fn mos_reset_flip_flops_assert_at_the_reported_delays() {
    if !installed() {
        return;
    }
    let started = Instant::now();
    let simulator = Ngspice {
        step_ps: 0.2,
        settle_ps: 150.0,
        ..Ngspice::new(RESET_SOURCE)
    };
    let (text, _) = characterize_with_report(RESET_SKELETON, &SWEEP, &simulator).unwrap();
    eprintln!(
        "characterized DFFRN and DFFNP in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for flop in &RESET_FLOPS {
        let cell = lib.cell(flop.cell).unwrap();
        let assertion = flop.assertion();
        let mut outputs = Vec::new();
        for &(output, output_edge) in flop.outputs {
            outputs.push(output);
            let pin = cell.pin(output).unwrap();
            let arc = pin
                .timing
                .iter()
                .find(|arc| arc.related_pin.as_deref() == Some(flop.pin))
                .unwrap_or_else(|| panic!("the arc from {} of {}/{}", flop.pin, flop.cell, output));
            assert_eq!(
                arc.timing_type,
                Some(if output_edge == Rise {
                    TimingType::Preset
                } else {
                    TimingType::Clear
                })
            );
            assert_eq!(
                arc.timing_sense,
                Some(if assertion == output_edge {
                    TimingSense::PositiveUnate
                } else {
                    TimingSense::NegativeUnate
                })
            );
            let (delay, transition, other_delay, other_transition) = if output_edge == Rise {
                (
                    &arc.cell_rise,
                    &arc.rise_transition,
                    &arc.cell_fall,
                    &arc.fall_transition,
                )
            } else {
                (
                    &arc.cell_fall,
                    &arc.fall_transition,
                    &arc.cell_rise,
                    &arc.rise_transition,
                )
            };
            assert!(other_delay.is_none() && other_transition.is_none());
            // The output ends at its reset level: the reset state, or its
            // inverse on QN.
            let rail = if (flop.reset_q_high) != (output == "QN") {
                1.2
            } else {
                0.0
            };
            for &slew in SWEEP.slews_ps {
                for &load in SWEEP.loads_ff {
                    let reading = asserted(flop, output, output_edge, slew, load);
                    let (delay_ps, slew_ps) = (
                        reading.delay_ps.expect("the output crosses its threshold"),
                        reading
                            .slew_ps
                            .expect("the output crosses both slew thresholds"),
                    );
                    assert!(
                        (reading.final_v - rail).abs() <= 0.05 * 1.2,
                        "{flop}/{output}: final {final_v}",
                        flop = flop.cell,
                        final_v = reading.final_v
                    );
                    let (d, t) = (value(delay, slew, load), value(transition, slew, load));
                    eprintln!(
                        "{}/{} {output_edge:?} slew {slew} load {load}: delay {d:.4} ps, hand-written {delay_ps:.4} ps ({:+.4}); transition {t:.4} ps, hand-written {slew_ps:.4} ps ({:+.4})",
                        flop.cell,
                        output,
                        delay_ps - d,
                        slew_ps - t
                    );
                    assert!(
                        (delay_ps - d).abs() <= ASSERTION_TOLERANCE_PS,
                        "{}/{} {output_edge:?} at slew {slew} and load {load}: delay {d} ps vs {delay_ps} ps",
                        flop.cell,
                        output
                    );
                    assert!(
                        (slew_ps - t).abs() <= ASSERTION_TOLERANCE_PS,
                        "{}/{} {output_edge:?} at slew {slew} and load {load}: transition {t} ps vs {slew_ps} ps",
                        flop.cell,
                        output
                    );
                }
            }
        }
        // The engine reads the library and times a path from the pin through
        // each of its assertion arcs, at each slew of the grid.
        for &slew in SWEEP.slews_ps {
            common::assertion_paths(&lib, flop.cell, flop.pin, &outputs, assertion, [slew, slew]);
        }
    }
}

#[test]
fn reset_assertion_measures_the_edge_after_reset_feedthrough() {
    if !installed() {
        return;
    }
    let lib = Library::from_ast(&parse(RESET_SKELETON).unwrap()).unwrap();
    let mut cell = lib.cell("DFFRN").unwrap().clone();
    cell.name = "RNCPL".into();
    let measure = |resistance| {
        let source = format!(
            "{RESET_SOURCE}\n\
             .subckt RNCPL CK D RN Q VDD VSS\n\
             Xcore CK D RN internal VDD VSS DFFRN\n\
             Ebuf buffered VSS internal VSS 1\n\
             Rout buffered Q {resistance}\n\
             Cfeed RN Q 20f\n\
             .ends RNCPL"
        );
        Ngspice::new(&source)
            .assert(&cell, SWEEP.corner, &[CLEAR_ASSERTION])
            .unwrap()[0]
    };
    // At 400 ohms, the feedthrough dips Q through 90% and 50%, then
    // Q recovers past both thresholds before the flop clears.
    // In a hand-written transient RN crosses 50% at 825.000 ps.
    // The falling edge to the clear rail crosses 90%, 50% and 10% at
    // 861.129 ps, 870.931 ps and 888.902 ps, respectively.
    let complete = measure(400);
    let delay = complete.delay_ps.unwrap();
    let slew = complete.slew_ps.unwrap();
    assert!((delay - 45.931).abs() <= ASSERTION_TOLERANCE_PS, "{delay}");
    assert!((slew - 27.773).abs() <= ASSERTION_TOLERANCE_PS, "{slew}");

    // At 1 kohm the rebound recrosses 50% alone. The last falling
    // crossings belong to separate edges even though Q reaches the rail.
    let partial = measure(1000);
    assert_eq!((partial.delay_ps, partial.slew_ps), (None, None));
    assert!(partial.final_v.abs() < 0.05 * SWEEP.corner.voltage);
}

#[test]
fn reset_assertion_measures_after_the_clock_feedthrough() {
    if !installed() {
        return;
    }
    // The falling clock couples into Q through Cfeed. At 2 fF the glitch
    // crosses 50% at 306.598 ps before Q recovers to the high rail.
    let source = format!(
        "{RESET_SOURCE}\n\
         .subckt coupled CK D RN Q VDD VSS\n\
         Xcore CK D RN internal VDD VSS DFFRN\n\
         Ebuf buffered VSS internal VSS 1\n\
         Rout buffered Q 2k\n\
         Cfeed CK Q 40f\n\
         .ends coupled"
    );
    let simulator = Ngspice::new(&source);
    let lib = Library::from_ast(&parse(RESET_SKELETON).unwrap()).unwrap();
    let mut cell = lib.cell("DFFRN").unwrap().clone();
    cell.name = "coupled".into();
    let settled = Assertion {
        assert_at_ps: 1050.0,
        horizon_ps: 1055.0,
        ..CLEAR_ASSERTION
    };
    // The ramp still starts at 1045 ps, but Q crosses before the lower
    // input threshold on a slow reset. The threshold delay is negative.
    let slow = Assertion {
        assert_at_ps: 1845.0,
        ramp_ps: 1000.0,
        horizon_ps: 2045.0,
        fall_v: 0.24,
        ..settled
    };
    // At 520 ps, Q has only recovered to 1.121 V, outside the 5% rail
    // tolerance, even though it later crosses all three thresholds.
    let unsettled = Assertion {
        assert_at_ps: 525.0,
        horizon_ps: 530.0,
        ..settled
    };
    let readings = simulator
        .assert(&cell, SWEEP.corner, &[settled, slow, unsettled])
        .unwrap();
    // Separate transient readings of output crossings from the ramp start.
    for (actual, (delay, slew)) in readings.iter().zip([(99.650, 185.58), (-13.92, 188.25)]) {
        assert!(
            (actual.delay_ps.unwrap() - delay).abs() <= ASSERTION_TOLERANCE_PS,
            "{actual:?}"
        );
        assert!(
            (actual.slew_ps.unwrap() - slew).abs() <= ASSERTION_TOLERANCE_PS,
            "{actual:?}"
        );
    }
    assert_eq!((readings[2].delay_ps, readings[2].slew_ps), (None, None));
    assert!(readings[2].final_v.abs() < 0.05 * SWEEP.corner.voltage);
}

// A skeleton whose clear has the polarity reversed against its subcircuit
// holds the pin at the level that asserts it through the clock-to-output
// captures: the output does not follow the data, and characterization fails
// with the measurement named, so no library is written.
#[test]
fn a_reversed_clear_polarity_gives_no_library() {
    if !installed() {
        return;
    }
    let simulator = Ngspice {
        step_ps: 0.2,
        settle_ps: 150.0,
        ..Ngspice::new(RESET_SOURCE)
    };
    let err = characterize(REVERSED_CLEAR, &SWEEP, &simulator).unwrap_err();
    eprintln!("reversed clear: {err}");
    assert!(matches!(&err, Error::Measurement(_)), "{err:?}");
    assert!(
        err.to_string()
            .contains("DFFRN/Q rise: the output did not hold the captured level"),
        "{err}"
    );
}
