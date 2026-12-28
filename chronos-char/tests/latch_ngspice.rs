//! Latches built from ngspice's built-in MOS models with original
//! parameters, characterized live: one open while its enable is high, one
//! open while it is low and with an inverting output. The data-to-output
//! and enable-to-output tables are checked at their four corners against
//! hand-written decks to 0.1 ps, and every reported setup and hold margin is
//! confirmed by separate decks at one resolution on either side of it, by
//! the level alone. A latch whose enable gates nothing is refused with the
//! typed error.

mod common;

use chronos::liberty::{parse, Library, Table, TimingArc, TimingType};
use chronos::sta::Transition::{self, Fall, Rise};
use chronos_char::{
    characterize_with_report, Check, Corner, Error, Limits, Ngspice, SetupHold, Sweep,
};
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::time::Instant;

const SKELETON: &str = include_str!("data/latch.lib");
const SOURCE: &str = ".include tests/data/models.sp\n.include tests/data/latch.sp";
const OPEN_SKELETON: &str = include_str!("data/latch_open.lib");
const OPEN_SOURCE: &str = ".include tests/data/models.sp\n.include tests/data/latch_open.sp";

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

const STEP: f64 = 0.2;
const SETTLE: f64 = 400.0;
// Allow 0.1 ps per interval for different breakpoints and settling, as
// the combinational live tests do.
const TOLERANCE: f64 = 0.1;

/// One latch: its cell, the edge its enable opens it on, and each output
/// with whether it inverts the state and its instance in a hand-written
/// deck, with the observed output on node `q`.
struct Latch {
    cell: &'static str,
    opening: Transition,
    outputs: &'static [(&'static str, bool, &'static str)],
}

const LATCHES: [Latch; 2] = [
    Latch {
        cell: "LATH",
        opening: Rise,
        outputs: &[("Q", false, "X e d q v 0 LATH")],
    },
    Latch {
        cell: "LATL",
        opening: Fall,
        outputs: &[
            ("Q", false, "X d e q qn v 0 LATL"),
            ("QN", true, "X d e qn q v 0 LATL"),
        ],
    },
];

/// Set by CI, which builds the pinned ngspice and puts it on the path, so
/// that a test reaching for a missing simulator fails instead of skipping.
const REQUIRE_NGSPICE: &str = "CHRONOS_REQUIRE_NGSPICE";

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
            if std::env::var_os(REQUIRE_NGSPICE).is_some_and(|value| !value.is_empty()) {
                panic!("{REQUIRE_NGSPICE} is set, so this test cannot skip: ngspice is absent from PATH");
            }
            eprintln!("skipping live latch characterization test: ngspice absent from PATH");
            false
        }
        Err(e) => panic!("ngspice -v: {e}"),
    }
}

fn simulator(source: &'static str) -> Ngspice<'static> {
    Ngspice {
        step_ps: STEP,
        settle_ps: SETTLE,
        ..Ngspice::new(source)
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

fn other(edge: Transition) -> Transition {
    match edge {
        Rise => Fall,
        Fall => Rise,
    }
}

fn name(edge: Transition) -> &'static str {
    match edge {
        Rise => "rise",
        Fall => "fall",
    }
}

fn check_types(latch: &Latch) -> [TimingType; 2] {
    match other(latch.opening) {
        Rise => [TimingType::SetupRising, TimingType::HoldRising],
        Fall => [TimingType::SetupFalling, TimingType::HoldFalling],
    }
}

/// The levels of the enable: the one that closes the latch and the one
/// that opens it.
fn levels(latch: &Latch) -> (f64, f64) {
    if latch.opening == Rise {
        (0.0, 1.2)
    } else {
        (1.2, 0.0)
    }
}

/// A ramp of duration `ramp` whose 50 % crossing is at `at`.
fn edge(at: f64, from: f64, to: f64, ramp: f64) -> String {
    format!("{}p {} {}p {}", at - ramp / 2.0, from, at + ramp / 2.0, to)
}

fn deck(title: String, body: String, end: f64, measures: &[String]) -> String {
    format!(
        "* hand-written latch check: {title}
.include models.sp
.include latch.sp
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
{body}
.tran {STEP}p {end}p 0 {STEP}p
{}
.end
",
        measures.join("\n")
    )
}

/// Run a hand-written deck on its own and return its measurements in
/// order, `t0` onwards and then `v_end`, in the units ngspice reports them:
/// seconds for times and volts for `v_end`. A trig-targ measurement states its target first, before the crossings it
/// was measured between.
fn run(deck: &str) -> Vec<f64> {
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
    let readings: Vec<_> = log
        .lines()
        .filter_map(|line| {
            let (key, rest) = line.split_once('=')?;
            let value = rest.split_whitespace().next()?.parse::<f64>().ok()?;
            Some((key.trim(), value))
        })
        .collect();
    let reading = |key: &str| {
        readings
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v)
            .unwrap_or_else(|| panic!("no {key} in {log}"))
    };
    let mut found: Vec<f64> = (0..)
        .map(|i| format!("t{i}"))
        .take_while(|key| readings.iter().any(|(k, _)| k == key))
        .map(|key| reading(&key))
        .collect();
    found.extend(
        readings
            .iter()
            .find(|(k, _)| *k == "v_end")
            .map(|(_, v)| *v),
    );
    found
}

/// A hand-written data-to-output deck: the enable at the level that opens
/// the latch, the data making a pulse whose 50 % crossings are at 100 and
/// 700 ps with the slew of the table point, and the observed output loaded.
/// It measures, in order, the output's rise and fall from the data's 50 %
/// crossings, the 10 % and 90 % crossings of its rise, and the 90 % and 10 %
/// crossings of its fall. Returns the deck and the data edges that give the
/// output's rise and fall.
fn through_deck(latch: &Latch, output: &str, slew: f64, load: f64) -> (String, [Transition; 2]) {
    let (_, open) = levels(latch);
    let &(_, inverting, instance) = latch.outputs.iter().find(|o| o.0 == output).unwrap();
    // The output rises with the data's rise through a non-inverting
    // output, and with the data's fall through an inverting one.
    let data_edges = [
        if inverting { Fall } else { Rise },
        if inverting { Rise } else { Fall },
    ];
    let body = format!(
        "Ve e 0 {open}\nVd d 0 PWL(0 0 {} {})\n{instance}\nCload q 0 {load}f",
        edge(100.0, 0.0, 1.2, ramp(slew)),
        edge(700.0, 1.2, 0.0, ramp(slew))
    );
    let measures = [
        format!(
            ".meas tran t0 trig v(d) val=0.6 {}=1 targ v(q) val=0.6 rise=1",
            name(data_edges[0])
        ),
        format!(
            ".meas tran t1 trig v(d) val=0.6 {}=1 targ v(q) val=0.6 fall=1",
            name(data_edges[1])
        ),
        ".meas tran t2 when v(q)=0.12 rise=1".to_owned(),
        ".meas tran t3 when v(q)=1.08 rise=1".to_owned(),
        ".meas tran t4 when v(q)=1.08 fall=1".to_owned(),
        ".meas tran t5 when v(q)=0.12 fall=1".to_owned(),
    ];
    let end = 700.0 + ramp(slew) + SETTLE;
    let text = deck(
        format!("{}, {output}, data {slew} ps, {load} fF", latch.cell),
        body,
        end,
        &measures,
    );
    (text, data_edges)
}

/// A hand-written enable-to-output deck, the characterizer's timeline in
/// miniature: the enable opens the latch at 100 ps, closes it at 400 ps and
/// opens it again at 775 ps, the measured edge; the data changed to the
/// level the output goes to at 525 ps, with the enable's slew, and holds.
/// It measures the enable's second opening crossing, then the output's 50 %
/// crossing of `output_edge` and its two slew thresholds after the closing.
fn opened_deck(
    latch: &Latch,
    output: &str,
    slew: f64,
    load: f64,
    output_edge: Transition,
) -> String {
    let (closed, open) = levels(latch);
    let &(_, inverting, instance) = latch.outputs.iter().find(|o| o.0 == output).unwrap();
    // The output goes to the level opposite to the data's first one, or to
    // the first one through an inverting output.
    let data_high = (output_edge == Fall) != inverting;
    let (d0, d1) = if data_high { (1.2, 0.0) } else { (0.0, 1.2) };
    let enable = [
        edge(100.0, closed, open, ramp(slew)),
        edge(400.0, open, closed, ramp(slew)),
        edge(775.0, closed, open, ramp(slew)),
    ]
    .join(" ");
    let body = format!(
        "Ve e 0 PWL(0 {closed} {enable})\nVd d 0 PWL(0 {d0} {})\n{instance}\nCload q 0 {load}f",
        edge(525.0, d0, d1, ramp(slew))
    );
    let (lo, hi) = if output_edge == Rise {
        (0.12, 1.08)
    } else {
        (1.08, 0.12)
    };
    let measures = [
        format!(".meas tran t0 when v(e)=0.6 {}=2", name(latch.opening)),
        format!(
            ".meas tran t1 when v(q)=0.6 {}=1 from=450p",
            name(output_edge)
        ),
        format!(
            ".meas tran t2 when v(q)={lo} {}=1 from=450p",
            name(output_edge)
        ),
        format!(
            ".meas tran t3 when v(q)={hi} {}=1 from=450p",
            name(output_edge)
        ),
    ];
    let end = 775.0 + SETTINGS.settled_ps + ramp(slew) + SETTLE;
    deck(
        format!(
            "{}, {output} {output_edge:?} when opened, {slew} ps, {load} fF",
            latch.cell
        ),
        body,
        end,
        &measures,
    )
}

/// A hand-written check against the closing edge at 700 ps, with the latch
/// open from the start: the data holds `data_high` until a crossing `before`
/// the edge and returns at `after` it, with `data_ramp`; the enable closes
/// with `enable_ramp`. It measures the output voltage where the
/// characterizer reads the final level of the same trial.
fn check_deck(
    latch: &Latch,
    data_high: bool,
    before: f64,
    after: f64,
    enable_ramp: f64,
    data_ramp: f64,
) -> String {
    let (closed, open) = levels(latch);
    let instance = latch.outputs[0].2;
    let (d0, d1) = if data_high { (1.2, 0.0) } else { (0.0, 1.2) };
    let body = format!(
        "Ve e 0 PWL(0 {open} {})\nVd d 0 PWL(0 {d0} {} {})\n{instance}\nCload q 0 {}f",
        edge(700.0, open, closed, enable_ramp),
        edge(700.0 - before, d0, d1, data_ramp),
        edge(700.0 + after, d1, d0, data_ramp),
        SWEEP.loads_ff[0]
    );
    let end = 700.0 + SETTINGS.settled_ps + data_ramp + SETTLE;
    let measures = [format!(".meas tran v_end find v(q) at={}p", end - STEP)];
    deck(
        format!(
            "{}, data {}, {before} ps before and {after} ps after the closing edge",
            latch.cell,
            if data_high { "high" } else { "low" }
        ),
        body,
        end,
        &measures,
    )
}

// The criterion of the characterizer for the checks, restated for the
// hand-written decks: the output ends within 5 % of the supply at the rail
// of the level the data holds at the closing edge.
fn ends_at(final_v: f64, q_high: bool) -> bool {
    let rail = if q_high { 1.2 } else { 0.0 };
    (final_v - rail).abs() <= 0.05 * 1.2
}

#[test]
fn mos_latches_time_as_characterized() {
    if !installed() {
        return;
    }
    let started = Instant::now();
    let (text, report) = characterize_with_report(SKELETON, &SWEEP, &simulator(SOURCE)).unwrap();
    eprintln!(
        "characterized LATH and LATL in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    for latch in &LATCHES {
        let cell = lib.cell(latch.cell).unwrap();
        assert_eq!(cell.latches.len(), 1);
        assert!(cell.ff.is_none());
        for pin in ["E", "D"] {
            assert!(cell.pin(pin).unwrap().capacitance.is_some_and(|c| c > 0.0));
        }
        for (output, _, _) in latch.outputs {
            let pin = cell.pin(output).unwrap();
            assert_eq!(pin.timing.len(), 2);
            let through = pin
                .timing
                .iter()
                .find(|a| a.related_pin.as_deref() == Some("D"))
                .unwrap();
            let opened = pin
                .timing
                .iter()
                .find(|a| a.related_pin.as_deref() == Some("E"))
                .unwrap();
            assert_eq!(through.timing_type, Some(TimingType::Combinational));
            assert_eq!(
                opened.timing_type,
                Some(if latch.opening == Rise {
                    TimingType::RisingEdge
                } else {
                    TimingType::FallingEdge
                })
            );
            // Delay and transition of both output edges at the four corners
            // of each table, against hand-written decks.
            for &slew in SWEEP.slews_ps {
                for &load in SWEEP.loads_ff {
                    let (deck, _) = through_deck(latch, output, slew, load);
                    let found = run(&deck);
                    let [delay_r, delay_f, rise_lo, rise_hi, fall_hi, fall_lo] =
                        found[..].try_into().unwrap();
                    // ngspice reports seconds.
                    let [delay_r, delay_f, rise_lo, rise_hi, fall_hi, fall_lo] =
                        [delay_r, delay_f, rise_lo, rise_hi, fall_hi, fall_lo].map(|t| t * 1e12);
                    for output_edge in [Rise, Fall] {
                        let (delay, transition, tables) = if output_edge == Rise {
                            (
                                delay_r,
                                rise_hi - rise_lo,
                                (&through.cell_rise, &through.rise_transition),
                            )
                        } else {
                            (
                                delay_f,
                                fall_lo - fall_hi,
                                (&through.cell_fall, &through.fall_transition),
                            )
                        };
                        for (table, expected, what) in [
                            (tables.0, delay, "delay"),
                            (tables.1, transition, "transition"),
                        ] {
                            let actual = value(table, slew, load);
                            assert!(
                                (actual - expected).abs() <= TOLERANCE,
                                "{cell}/{output} data {output_edge:?} {what} at {slew} ps, {load} fF: {actual} vs {expected} ps",
                                cell = latch.cell
                            );
                        }
                    }
                    for output_edge in [Rise, Fall] {
                        let found = run(&opened_deck(latch, output, slew, load, output_edge));
                        let [ck, q, lo, hi] = found[..].try_into().unwrap();
                        // ngspice reports seconds.
                        let [ck, q, lo, hi] = [ck, q, lo, hi].map(|t| t * 1e12);
                        let (delay, transition, tables) = if output_edge == Rise {
                            (
                                q - ck,
                                hi - lo,
                                (&opened.cell_rise, &opened.rise_transition),
                            )
                        } else {
                            (
                                q - ck,
                                hi - lo,
                                (&opened.cell_fall, &opened.fall_transition),
                            )
                        };
                        for (table, expected, what) in [
                            (tables.0, delay, "delay"),
                            (tables.1, transition, "transition"),
                        ] {
                            let actual = value(table, slew, load);
                            assert!(
                                (actual - expected).abs() <= TOLERANCE,
                                "{cell}/{output} enable {output_edge:?} {what} at {slew} ps, {load} fF: {actual} vs {expected} ps",
                                cell = latch.cell
                            );
                        }
                    }
                }
            }
        }
        // Setup and hold at the four corners of each table, by the level
        // alone, on the first output at the smallest load.
        let (_, inverting, _) = latch.outputs[0];
        for (kind, check_kind) in check_types(latch)
            .into_iter()
            .zip([Check::Setup, Check::Hold])
        {
            let group = check(&lib, latch.cell, kind);
            assert_eq!(group.related_pin.as_deref(), Some("E"));
            for (table, data_edge) in [
                (&group.rise_constraint, Rise),
                (&group.fall_constraint, Fall),
            ] {
                for &enable_slew in SWEEP.slews_ps {
                    for &data_slew in SWEEP.slews_ps {
                        let reported = value(table, enable_slew, data_slew);
                        // The constrained transition leaves the first data
                        // level in a setup trial and returns to it in a hold
                        // trial; the output ends at the other level.
                        let data_high = match check_kind {
                            Check::Setup => data_edge == Fall,
                            Check::Hold => data_edge == Rise,
                            _ => unreachable!("a data check"),
                        };
                        let stimulus = |margin: f64| {
                            let (before, after) = match check_kind {
                                Check::Setup => (margin, SETTINGS.settled_ps),
                                Check::Hold => (SETTINGS.settled_ps, margin),
                                _ => unreachable!("a data check"),
                            };
                            let deck = check_deck(
                                latch,
                                data_high,
                                before,
                                after,
                                ramp(enable_slew),
                                ramp(data_slew),
                            );
                            run(&deck)[0]
                        };
                        let q_high = data_high == inverting;
                        let above = stimulus(reported + SETTINGS.limits.resolution_ps);
                        let below = stimulus(reported - SETTINGS.limits.resolution_ps);
                        eprintln!(
                            "{} {} {}: {:.3} ps; +res final {:.3}; -res final {:.3}",
                            latch.cell,
                            check_kind,
                            if data_edge == Rise { "rise" } else { "fall" },
                            reported,
                            above,
                            below
                        );
                        assert!(
                            ends_at(above, q_high),
                            "{}: {} at {reported} ps + resolution should hold the level: {above}",
                            latch.cell,
                            check_kind
                        );
                        assert!(
                            !ends_at(below, q_high),
                            "{}: {} at {reported} ps - resolution should fail: {below}",
                            latch.cell,
                            check_kind
                        );
                    }
                }
            }
        }
    }
    // Every table point reports its runs, and its margin is the one written.
    assert_eq!(report.searches.len(), LATCHES.len() * 2 * 2 * 4);
    for s in &report.searches {
        let latch = LATCHES.iter().find(|l| l.cell == s.cell).unwrap();
        let [setup, hold] = check_types(latch);
        let kind = match s.check {
            Check::Setup => setup,
            Check::Hold => hold,
            _ => panic!("no reset pin to check"),
        };
        let group = check(&lib, &s.cell, kind);
        let table = if s.edge == Rise {
            &group.rise_constraint
        } else {
            &group.fall_constraint
        };
        assert_eq!(s.pin, "D");
        assert_eq!(s.margin_ps, value(table, s.clock_slew_ps, s.data_slew_ps));
        assert!((3..=24).contains(&s.runs), "{s:?}");
        eprintln!(
            "{}/{} {} {}: {:.3} ps in {} runs",
            s.cell, s.pin, s.check, s.edge, s.margin_ps, s.runs
        );
    }
    // The engine reads the library and times a design with each latch.
    common::latch_stages(&lib, "LATH", "E", "D", &["Q"]);
    common::latch_stages(&lib, "LATL", "E", "D", &["Q", "QN"]);
}

#[test]
fn a_latch_whose_enable_gates_nothing_is_refused() {
    if !installed() {
        return;
    }
    let err = characterize_with_report(OPEN_SKELETON, &SWEEP, &simulator(OPEN_SOURCE)).unwrap_err();
    assert!(
        matches!(&err, Error::Transparent { cell, pin } if cell == "LATOPEN" && pin == "Q"),
        "{err:?}"
    );
    assert!(
        err.to_string()
            .contains("LATOPEN stays transparent after its enable closes"),
        "{err}"
    );
}
