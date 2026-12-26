//! Flip-flops built from ngspice's built-in MOS models with original
//! parameters, characterized live. Each reported margin is confirmed by
//! separate hand-written decks at one resolution on either side of it.

mod common;

use chronos::liberty::{parse, Library, Table, TimingArc, TimingType};
use chronos::sta::Transition::{Fall, Rise};
use chronos_char::{
    characterize_with_report, Check, Corner, Error, Limits, Ngspice, SetupHold, Sweep,
};
use std::io::Write as _;
use std::process::{Command, Stdio};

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

fn check<'a>(lib: &'a Library, cell: &str, kind: TimingType) -> &'a TimingArc {
    lib.cell(cell)
        .unwrap()
        .pin("D")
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
            let group = check(&lib, cell, kind);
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
        };
        let group = check(&lib, &s.cell, kind);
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
