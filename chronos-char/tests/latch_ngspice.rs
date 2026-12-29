//! Latches built from ngspice's built-in MOS models with original
//! parameters, characterized live: one open while its enable is high, one
//! open while it is low and with an inverting output, and the same two with
//! an asynchronous clear, the second also with a preset. The data-to-output
//! and enable-to-output tables are checked at their four corners against
//! hand-written decks to 0.1 ps, and every reported setup, hold, recovery
//! and removal margin is confirmed by separate decks at one resolution on
//! either side of it, by the level alone; each assertion delay and
//! transition against a deck of its own. A latch whose enable gates nothing
//! is refused with the typed error. The power of the latches is read back
//! against a recording of every deck, each written value against the rule
//! applied to that recording, a full enable cycle against a hand-written
//! deck of its own, and `report_power` of OpenSTA against the tables.

mod common;

use chronos::liberty::{
    parse, Cell, Expr, InternalPower, Library, PowerTable, Table, TimingArc, TimingSense,
    TimingType,
};
use chronos::sta::Transition::{self, Fall, Rise};
use chronos_char::{
    characterize_with_report, Assertion, Capture, Check, Corner, Error, Limits, Measurement,
    Ngspice, Outcome, Rest, SetupHold, Simulator, Stimulus, Sweep, Toggle, Toggled,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Instant;

const SKELETON: &str = include_str!("data/latch.lib");
const SOURCE: &str = ".include tests/data/models.sp\n.include tests/data/latch.sp";
const OPEN_SKELETON: &str = include_str!("data/latch_open.lib");
const OPEN_SOURCE: &str = ".include tests/data/models.sp\n.include tests/data/latch_open.sp";
const RESET_SKELETON: &str = include_str!("data/latch_reset.lib");
const RESET_SOURCE: &str = ".include tests/data/models.sp\n.include tests/data/latch_reset.sp";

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

fn simulator(source: &str) -> Ngspice<'_> {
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
    deck_in("latch.sp", title, body, end, measures)
}

fn deck_in(file: &str, title: String, body: String, end: f64, measures: &[String]) -> String {
    format!(
        "* hand-written latch check: {title}
.include models.sp
.include {file}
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
    let log = common::ngspice::run(deck);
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
    if !common::ngspice::installed("latch characterization") {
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
    if !common::ngspice::installed("latch characterization") {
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

// A latch with an asynchronous pin, or both a clear and a preset: the edge
// its enable opens it on, each pin with the rail it asserts and the state it
// holds, the level every pin rests at when inactive, for the hand-written
// decks, its instance in a hand-written deck, with the observed output on
// node `q`, the pin under test on node `rst` and every other asynchronous
// pin on node `other`, and each output with whether it inverts the state.
struct ResetLatch {
    cell: &'static str,
    opening: Transition,
    pins: &'static [(&'static str, f64, bool)],
    inactive: &'static [(&'static str, f64)],
    instance: &'static str,
    outputs: &'static [(&'static str, bool)],
}

const RESET_LATCHES: [ResetLatch; 2] = [
    // LATH, cleared while RN is low.
    ResetLatch {
        cell: "LATHR",
        opening: Rise,
        pins: &[("RN", 0.0, false)],
        inactive: &[("RN", 1.2)],
        instance: "X e d {RN} q v 0 LATHR",
        outputs: &[("Q", false)],
    },
    // LATL, cleared while RN is low and preset while P is high; the preset
    // dominates while both assert.
    ResetLatch {
        cell: "LATLRP",
        opening: Fall,
        pins: &[("RN", 0.0, false), ("P", 1.2, true)],
        inactive: &[("RN", 1.2), ("P", 0.0)],
        instance: "X d {RN} e {P} q qn v 0 LATLRP",
        outputs: &[("Q", false), ("QN", true)],
    },
];

impl ResetLatch {
    /// The edge of the enable that closes the latch.
    fn closing(&self) -> Transition {
        other(self.opening)
    }

    /// The sources holding every pin but `pin` inactive in a hand-written
    /// deck, on the node `other` for the first and `other2` for the next.
    fn others(&self, pin: &str) -> String {
        self.inactive
            .iter()
            .filter(|(name, _)| *name != pin)
            .enumerate()
            .map(|(i, (_, level))| {
                let node = if i == 0 { "other" } else { "other2" };
                format!("V{node} {node} 0 {level}\n")
            })
            .collect()
    }

    /// The instance in a hand-written deck on `pin`: the template names each
    /// asynchronous pin's node `{RN}` and so on, which is `rst` for the pin
    /// under test and `other` for the other one.
    fn instance(&self, pin: &str) -> String {
        self.pins
            .iter()
            .filter(|(name, _, _)| *name != pin)
            .fold(self.instance.to_owned(), |text, (name, _, _)| {
                text.replace(&format!("{{{name}}}"), "other")
            })
            .replace(&format!("{{{pin}}}"), "rst")
    }
}

// A hand-written reset check of a latch on its own: the characterizer's
// bench against the closing edge at 700 ps, the enable open from the start,
// closed from 100 to 400 ps; the data at the level opposite to the reset
// state; the pin asserted until it releases, a settled 200 ps before the
// closing edge in the reference of recovery, a margin before it in a
// recovery trial and after it in a removal trial. It measures the output
// voltage where the characterizer reads the final level of the same trial.
fn latch_reset_deck(
    latch: &ResetLatch,
    pin: &(&str, f64, bool),
    recovery: bool,
    margin: f64,
    (enable_ramp, release_ramp): (f64, f64),
) -> String {
    let (closed, open) = match latch.opening {
        Rise => (0.0, 1.2),
        Fall => (1.2, 0.0),
    };
    let release_at = if recovery {
        700.0 - margin
    } else {
        700.0 + margin
    };
    let data = if pin.2 { 0.0 } else { 1.2 };
    let released = 1.2 - pin.1;
    let body = format!(
        "Ve e 0 PWL(0 {open} {} {} {})\nVd d 0 {data}\nVrst rst 0 PWL(0 {} {})\n{}{}\nCload q 0 2f",
        edge(100.0, open, closed, enable_ramp),
        edge(400.0, closed, open, enable_ramp),
        edge(700.0, open, closed, enable_ramp),
        pin.1,
        edge(release_at, pin.1, released, release_ramp),
        latch.others(pin.0),
        latch.instance(pin.0)
    );
    let end = 1000.0 + release_ramp + SETTLE;
    let measures = [format!(".meas tran v_end find v(q) at={}p", end - STEP)];
    deck_in(
        "latch_reset.sp",
        format!(
            "{}, {}, pin {}, margin {margin} ps",
            latch.cell,
            if recovery { "recovery" } else { "removal" },
            pin.0
        ),
        body,
        end,
        &measures,
    )
}

// A hand-written assertion of a latch's pin: the enable opens the latch at
// 100 ps and closes it at 400 ps with the slowest ramp of the grid, the
// data at the level opposite to the reset state, and the pin resting
// inactive until its assertion, a ramp centred on 1000 ps. `output` carries
// `load_ff`; the deck measures the delay from the pin's 50 % crossing to
// the output's, and the transition between the output's 10 % and 90 %
// crossings.
fn latch_assertion_deck(
    latch: &ResetLatch,
    pin: &(&str, f64, bool),
    output: &str,
    output_edge: Transition,
    ramp_ps: f64,
    load_ff: f64,
) -> String {
    let (closed, open) = match latch.opening {
        Rise => (0.0, 1.2),
        Fall => (1.2, 0.0),
    };
    let data = if pin.2 { 0.0 } else { 1.2 };
    let released = 1.2 - pin.1;
    let assertion = if pin.1 > 0.0 { Rise } else { Fall };
    let driven = if output_edge == Rise { "rise" } else { "fall" };
    let (lo, hi) = if output_edge == Rise {
        (0.12, 1.08)
    } else {
        (1.08, 0.12)
    };
    let node = if output == "Q" {
        "q".to_owned()
    } else {
        output.to_lowercase()
    };
    let body = format!(
        "Ve e 0 PWL(0 {closed} {} {})\nVd d 0 {data}\nVrst rst 0 PWL(0 {released} {})\n{}{}\nCload {node} 0 {load_ff}f",
        edge(100.0, closed, open, ramp(32.0)),
        edge(400.0, open, closed, ramp(32.0)),
        edge(1000.0, released, pin.1, ramp_ps),
        latch.others(pin.0),
        latch.instance(pin.0)
    );
    let start = 1000.0 - ramp_ps / 2.0;
    let end = 1000.0 + ramp_ps + SETTLE;
    let measures = [
        format!(
            ".meas tran t0 when v(rst)=0.6 {assertion_name}=1",
            assertion_name = if assertion == Rise { "rise" } else { "fall" }
        ),
        format!(".meas tran t1 when v({node})=0.6 {driven}=1 TD={start}p"),
        format!(".meas tran t2 when v({node})={lo} {driven}=1 TD={start}p"),
        format!(".meas tran t3 when v({node})={hi} {driven}=1 TD={start}p"),
        format!(".meas tran v_end find v({node}) at={}p", end - STEP),
    ];
    deck_in(
        "latch_reset.sp",
        format!(
            "{}, pin {}/{output} {driven}, ramp {ramp_ps} ps, load {load_ff} fF",
            latch.cell, pin.0
        ),
        body,
        end,
        &measures,
    )
}

/// The hand-written deck's delay and transition, in ps, of one assertion.
fn latch_asserted(
    latch: &ResetLatch,
    pin: &(&str, f64, bool),
    output: &str,
    output_edge: Transition,
    slew: f64,
    load_ff: f64,
) -> (f64, f64, f64) {
    let found = run(&latch_assertion_deck(
        latch,
        pin,
        output,
        output_edge,
        ramp(slew),
        load_ff,
    ));
    assert_eq!(found.len(), 5, "{found:?}");
    (
        (found[1] - found[0]) * 1e12,
        (found[3] - found[2]).abs() * 1e12,
        found[4],
    )
}

fn check_on<'a>(lib: &'a Library, cell: &str, pin: &str, kind: TimingType) -> &'a TimingArc {
    lib.cell(cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .timing
        .iter()
        .find(|arc| arc.timing_type == Some(kind))
        .unwrap()
}

// Latches with an asynchronous clear, or a clear and a preset. Each pin's
// recovery and removal margins against the closing edge are confirmed by
// two hand-written decks at one resolution on either side of the reported
// margin, by the level alone, with the other pin inactive; each delay and
// transition from its assertion against a deck of its own; and the library
// times a design in `chronos::sta`, which reports both checks on each pin
// and a path from each pin through its assertion arcs. Both pins of LATLRP
// asserted together leave Q high and QN low, as the skeleton states, and a
// skeleton stating the opposite is refused. Reproduce with ngspice on
// `PATH`, from the workspace root:
//
// ```sh
// cargo test -p chronos-char --test latch_ngspice mos_latches_with_reset_pins -- --nocapture
// ```
#[test]
fn mos_latches_with_reset_pins() {
    if !common::ngspice::installed("latch characterization") {
        return;
    }
    let started = Instant::now();
    let backend = Ngspice {
        step_ps: STEP,
        settle_ps: SETTLE,
        ..Ngspice::new(RESET_SOURCE)
    };
    let (text, report) = characterize_with_report(RESET_SKELETON, &SWEEP, &backend).unwrap();
    eprintln!(
        "characterized LATHR and LATLRP in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let resolution = SETTINGS.limits.resolution_ps;
    for latch in &RESET_LATCHES {
        let cell = lib.cell(latch.cell).unwrap();
        let closing = latch.closing();
        let kinds = match closing {
            Rise => (TimingType::RecoveryRising, TimingType::RemovalRising),
            Fall => (TimingType::RecoveryFalling, TimingType::RemovalFalling),
        };
        let mut outputs = Vec::new();
        for (output, inverting) in latch.outputs {
            outputs.push(*output);
            // The data-to-output and enable-to-output arcs are still there.
            let pin = cell.pin(output).unwrap();
            assert_eq!(pin.timing.len(), 2 + latch.pins.len());
            assert_eq!(pin.timing[0].timing_type, Some(TimingType::Combinational));
            for (index, reset) in latch.pins.iter().enumerate() {
                let release = if reset.1 > 0.0 { Fall } else { Rise };
                let assertion = other(release);
                let output_edge = if reset.2 != *inverting { Rise } else { Fall };
                let arc = &pin.timing[2 + index];
                assert_eq!(arc.related_pin.as_deref(), Some(reset.0));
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
                let (delay, transition) = if output_edge == Rise {
                    (&arc.cell_rise, &arc.rise_transition)
                } else {
                    (&arc.cell_fall, &arc.fall_transition)
                };
                let rail = if reset.2 != *inverting { 1.2 } else { 0.0 };
                for &slew in SWEEP.slews_ps {
                    for &load in SWEEP.loads_ff {
                        let (delay_ps, slew_ps, final_v) =
                            latch_asserted(latch, reset, output, output_edge, slew, load);
                        assert!((final_v - rail).abs() <= 0.05 * 1.2, "{final_v}");
                        let (d, t) = (value(delay, slew, load), value(transition, slew, load));
                        eprintln!(
                            "{}/{output} from {} {output_edge:?} slew {slew} load {load}: delay {d:.4} ps, hand-written {delay_ps:.4} ps ({:+.4}); transition {t:.4} ps, hand-written {slew_ps:.4} ps ({:+.4})",
                            latch.cell, reset.0, delay_ps - d, slew_ps - t
                        );
                        assert!(
                            (delay_ps - d).abs() <= TOLERANCE,
                            "{latch_cell}/{output}",
                            latch_cell = latch.cell
                        );
                        assert!(
                            (slew_ps - t).abs() <= TOLERANCE,
                            "{latch_cell}/{output}",
                            latch_cell = latch.cell
                        );
                    }
                }
            }
        }
        for reset in latch.pins {
            let release = if reset.1 > 0.0 { Fall } else { Rise };
            assert!(cell
                .pin(reset.0)
                .unwrap()
                .capacitance
                .is_some_and(|c| c > 0.0));
            for (kind, recovery) in [(kinds.0, true), (kinds.1, false)] {
                let group = check_on(&lib, latch.cell, reset.0, kind);
                assert_eq!(group.related_pin.as_deref(), Some("E"));
                let table = if release == Rise {
                    assert!(group.fall_constraint.is_none());
                    &group.rise_constraint
                } else {
                    assert!(group.rise_constraint.is_none());
                    &group.fall_constraint
                };
                for &enable_slew in SWEEP.slews_ps {
                    for &release_slew in SWEEP.slews_ps {
                        let reported = value(table, enable_slew, release_slew);
                        let stimulus = |margin: f64| {
                            let found = run(&latch_reset_deck(
                                latch,
                                reset,
                                recovery,
                                margin,
                                (ramp(enable_slew), ramp(release_slew)),
                            ));
                            found[0]
                        };
                        let above = stimulus(reported + resolution);
                        let below = stimulus(reported - resolution);
                        let q_high = !reset.2;
                        eprintln!(
                            "{} {kind:?} {release:?}: {reported:.3} ps; +res final {above:.3}; -res final {below:.3}",
                            latch.cell
                        );
                        if recovery {
                            assert!(ends_at(above, q_high), "{kind:?}: {above}");
                            assert!(!ends_at(below, q_high), "{kind:?}: {below}");
                        } else {
                            assert!(ends_at(above, !q_high), "{kind:?}: {above}");
                            assert!(!ends_at(below, !q_high), "{kind:?}: {below}");
                        }
                    }
                }
            }
            // The engine reports both checks on the pin and times a path
            // from it through each assertion arc; the latch is not read as
            // transparent, so its data-to-output arc rivals the transition
            // at the output.
            common::reset_checks(
                &lib,
                latch.cell,
                "E",
                "D",
                outputs[0],
                reset.0,
                closing == Rise,
                release,
            );
            for &slew in SWEEP.slews_ps {
                common::assertion_paths(
                    &lib,
                    latch.cell,
                    "E",
                    "D",
                    reset.0,
                    &outputs,
                    other(release),
                    [slew, slew],
                    &[("D", 10.0)],
                );
            }
        }
    }
    // The power of the reset latches: ten leakage groups for LATHR and
    // eighteen for LATLRP, each realizable state of the enable, the data,
    // the pins and the bit selecting exactly one, an asserted pin holding
    // its state at either data level.
    // The enable states its energies only with every pin inactive, and
    // each output has a group related to the data and one related to the
    // enable.
    for latch in &RESET_LATCHES {
        let cell = lib.cell(latch.cell).unwrap();
        let open = latch.opening == Rise;
        let count = 6 + 4 * latch.pins.len() + 4 * usize::from(latch.pins.len() == 2);
        assert_eq!(cell.leakage_power.len(), count, "{}", latch.cell);
        let mut largest = 0.0_f64;
        for e in [false, true] {
            for d in [false, true] {
                for levels in 0..1 << latch.pins.len() {
                    for iq in [false, true] {
                        // Bit i of `levels` is pin i high.
                        let level = |i: usize| levels & (1 << i) != 0;
                        let asserted = |i: usize| level(i) == (latch.pins[i].1 > 0.0);
                        // A pin alone forces its reset state, and both the
                        // first variable's level, H in this skeleton.
                        let forced = if latch.pins.len() == 2 && asserted(0) && asserted(1) {
                            Some(true)
                        } else {
                            (0..latch.pins.len())
                                .filter(|&i| asserted(i))
                                .map(|i| latch.pins[i].2)
                                .reduce(|a, b| a == b)
                        };
                        let unrealizable = match forced {
                            Some(f) => iq != f,
                            None => e == open && d != iq,
                        };
                        let selected: Vec<_> = cell
                            .leakage_power
                            .iter()
                            .filter(|g| {
                                Expr::parse(g.when.as_deref().unwrap()).unwrap().eval(
                                    &|name: &str| {
                                        Some(match name {
                                            "E" => e,
                                            "D" => d,
                                            "IQ" => iq,
                                            other => level(
                                                latch
                                                    .pins
                                                    .iter()
                                                    .position(|pin| pin.0 == other)
                                                    .unwrap_or_else(|| {
                                                        panic!("unexpected {other}")
                                                    }),
                                            ),
                                        })
                                    },
                                )
                            })
                            .collect();
                        if unrealizable {
                            assert!(
                                selected.is_empty(),
                                "unrealizable {} E={e} D={d} levels={levels} IQ={iq}",
                                latch.cell
                            );
                        } else {
                            assert_eq!(
                                selected.len(),
                                1,
                                "{} E={e} D={d} levels={levels} IQ={iq}",
                                latch.cell
                            );
                            // With both pins asserted the preset of
                            // LATLRP fights the inverter of its loop, a
                            // direct path from the supply; the other states
                            // leak through gmin alone.
                            assert!(selected[0].value.is_finite() && selected[0].value > 0.0);
                            eprintln!(
                                "{} {}: {:.6e} W",
                                latch.cell,
                                selected[0].when.as_deref().unwrap(),
                                selected[0].value
                            );
                            largest = largest.max(selected[0].value);
                        }
                    }
                }
            }
        }
        assert!((cell.cell_leakage_power.unwrap() - largest).abs() <= 1e-12 * largest);
        let inactive: Vec<String> = latch
            .inactive
            .iter()
            .map(|(name, level)| {
                if *level > 0.0 {
                    (*name).to_owned()
                } else {
                    format!("!{name}")
                }
            })
            .collect();
        // The groups of the enable under an asserted pin name the data, and
        // are compared with decks of their own.
        let enable: Vec<_> = cell
            .pin("E")
            .unwrap()
            .internal_power
            .iter()
            .filter(|g| !stated(g.when.as_deref().unwrap()).contains_key("D"))
            .collect();
        assert_eq!(enable.len(), 2, "{}", latch.cell);
        for (g, stored) in enable.into_iter().zip(["!IQ", "IQ"]) {
            assert_eq!(g.related_pin.as_deref(), Some("E"));
            let expected: Vec<String> = inactive
                .iter()
                .cloned()
                .chain([stored.to_owned()])
                .collect();
            assert_eq!(
                g.when.as_deref(),
                Some(expected.join("&").as_str()),
                "{}",
                latch.cell
            );
            assert!(g.rise_power.is_some() && g.fall_power.is_some());
        }
        for (output, _) in latch.outputs {
            let groups = &cell.pin(output).unwrap().internal_power;
            let related: Vec<_> = groups
                .iter()
                .map(|g| g.related_pin.as_deref().unwrap())
                .collect();
            assert_eq!(related, ["D", "E"], "{}/{output}", latch.cell);
            assert!(groups.iter().all(|g| g.when.is_none()));
            assert!(groups
                .iter()
                .all(|g| g.rise_power.is_some() && g.fall_power.is_some()));
        }
    }
    // Every table point reports its runs, and its margin is the one
    // written: setup and hold over two data edges and, per pin, recovery
    // and removal over its one release edge.
    let tables = RESET_LATCHES
        .iter()
        .map(|l| 4 + 2 * l.pins.len())
        .sum::<usize>();
    assert_eq!(
        report.searches.len(),
        tables * SWEEP.slews_ps.len() * SWEEP.slews_ps.len()
    );
    for s in &report.searches {
        assert!((3..=24).contains(&s.runs), "{s:?}");
        let latch = RESET_LATCHES.iter().find(|l| l.cell == s.cell).unwrap();
        let closing = latch.closing();
        let kind = match s.check {
            Check::Setup => match closing {
                Rise => TimingType::SetupRising,
                Fall => TimingType::SetupFalling,
            },
            Check::Hold => match closing {
                Rise => TimingType::HoldRising,
                Fall => TimingType::HoldFalling,
            },
            Check::Recovery => match closing {
                Rise => TimingType::RecoveryRising,
                Fall => TimingType::RecoveryFalling,
            },
            Check::Removal => match closing {
                Rise => TimingType::RemovalRising,
                Fall => TimingType::RemovalFalling,
            },
        };
        let group = check_on(&lib, &s.cell, &s.pin, kind);
        let table = if s.edge == Rise {
            &group.rise_constraint
        } else {
            &group.fall_constraint
        };
        assert_eq!(s.margin_ps, value(table, s.clock_slew_ps, s.data_slew_ps));
    }
    // Both pins of LATLRP assert on one ramp: the preset dominates, so Q
    // ends high and QN low. The opening capture lets the data's level, 0,
    // through, so Q starts low.
    let lib = Library::from_ast(&parse(RESET_SKELETON).unwrap()).unwrap();
    let cell = lib.cell("LATLRP").unwrap();
    let deck = Assertion {
        clock: "E",
        data: "D",
        output: "Q",
        clock_edge: Fall,
        output_edge: Rise,
        clock_at_ps: [50.0, 300.0],
        data_high: false,
        pin: "RN",
        active_high: false,
        asserted: Some(("P", true)),
        assert_at_ps: 825.0,
        ramp_ps: 10.0,
        horizon_ps: 830.0,
        clock_ramp_ps: 40.0,
        load_ff: 2.0,
        load_all_outputs: false,
        rise_v: 0.6,
        fall_v: 0.6,
        output_v: 0.6,
        slew_from_v: 0.12,
        slew_to_v: 1.08,
    };
    let readings = backend
        .assert(
            cell,
            SWEEP.corner,
            &[
                deck,
                Assertion {
                    output: "QN",
                    output_edge: Fall,
                    ..deck
                },
            ],
        )
        .unwrap();
    for (reading, rail) in readings.iter().zip([1.2, 0.0]) {
        eprintln!("both asserted: {reading:?}");
        assert!((reading.final_v - rail).abs() <= 0.05 * 1.2, "{reading:?}");
    }
    // A skeleton stating the opposite, that the clear dominates, is refused
    // with the typed error naming both pins.
    let wrong = RESET_SKELETON
        .replace("clear_preset_var1 : H;", "clear_preset_var1 : L;")
        .replace("clear_preset_var2 : L;", "clear_preset_var2 : H;");
    assert_ne!(wrong, RESET_SKELETON);
    let err = characterize_with_report(&wrong, &SWEEP, &backend).unwrap_err();
    eprintln!("clear stated to dominate: {err}");
    assert!(
        matches!(
            &err,
            Error::ResetLevels { cell, clear, preset, output, edge: Fall, reading }
                if cell == "LATLRP" && clear == "RN" && preset == "P" && output == "Q" && *reading > 1.1
        ),
        "{err:?}"
    );
}

#[test]
fn simultaneous_controls_must_dominate_while_the_latch_is_open() {
    if !common::ngspice::installed("latch characterization") {
        return;
    }
    // RN and the active-low enable together pull b high strongly enough
    // to override the preset. With the latch closed this path is off.
    let circuit = include_str!("data/latch_reset.sp").replace(
        ".ends LATLRP",
        "Mpx n RN VDD VDD pch W=48u L=0.18u\nMpy b E n VDD pch W=48u L=0.18u\n.ends LATLRP",
    );
    let source = format!(".include tests/data/models.sp\n{circuit}");
    // Only LATLRP is under test.
    let (header, cells) = RESET_SKELETON.split_once("  cell (LATHR)").unwrap();
    let (_, latch) = cells.split_once("  cell (LATLRP)").unwrap();
    let skeleton = format!("{header}  cell (LATLRP){latch}");
    let err = characterize_with_report(&skeleton, &SWEEP, &simulator(&source)).unwrap_err();
    eprintln!("open LATLRP: {err}");
    assert!(
        matches!(&err, Error::ResetLevels { cell, clear, preset, output, edge: Rise, reading }
            if cell == "LATLRP" && clear == "RN" && preset == "P" && output == "Q" && reading.abs() <= 0.06),
        "{err}"
    );
}

// The power of the latches. Record what every data-to-output reading,
// power deck and resting state read, to check each written value against
// the arithmetic of the rule independently of the writer.

/// One reading of the data-to-output sweep of an output.
#[derive(Clone, Debug)]
struct ThroughReading {
    cell: String,
    output: String,
    slew_ps: f64,
    load_ff: f64,
    input_edge: Transition,
    /// Whether the run loaded every output, not the measured one alone.
    all_loaded: bool,
    supply_fc: f64,
    rest_ps: [f64; 2],
}

/// One hold or step deck of an output at a grid point.
#[derive(Clone, Debug)]
struct EdgeDeck {
    cell: String,
    /// Whether the data steps to the other bit; a hold's sits at its bit.
    step: bool,
    slew_ps: f64,
    load_ff: f64,
    /// The stored bit before the measured opening edge.
    stored: bool,
    supply_fc: [f64; 2],
    rest_ps: [f64; 2],
}

#[derive(Clone, Debug)]
struct Resting {
    cell: String,
    enable_high: bool,
    data_high: bool,
    state_high: bool,
    amperes: f64,
}

struct PowerRecorded<'a> {
    backend: Ngspice<'a>,
    through: RefCell<Vec<ThroughReading>>,
    decks: RefCell<Vec<EdgeDeck>>,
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
        let values = self.backend.simulate(cell, corner, points)?;
        let mut through = self.through.borrow_mut();
        for (p, value) in points.iter().zip(&values) {
            through.push(ThroughReading {
                cell: cell.name.clone(),
                output: p.output.to_owned(),
                // The skeleton states 10-90 % slews without a derate.
                slew_ps: p.ramp_ps * 0.8,
                load_ff: p.load_ff,
                input_edge: p.input_edge,
                all_loaded: !p.also_loaded.is_empty(),
                supply_fc: value.supply_fc,
                rest_ps: value.rest_ps,
            });
        }
        Ok(values)
    }

    fn resting(&self, cell: &Cell, corner: Corner, states: &[Rest<'_>]) -> Result<Vec<f64>, Error> {
        let amperes = self.backend.resting(cell, corner, states)?;
        let mut resting = self.resting.borrow_mut();
        for (r, a) in states.iter().zip(&amperes) {
            resting.push(Resting {
                cell: cell.name.clone(),
                enable_high: r.clock_high,
                data_high: r.data_high,
                state_high: r.state_high,
                amperes: *a,
            });
        }
        Ok(amperes)
    }

    fn toggle(
        &self,
        cell: &Cell,
        corner: Corner,
        toggles: &[Toggle<'_>],
    ) -> Result<Vec<Toggled>, Error> {
        self.backend.toggle(cell, corner, toggles)
    }

    fn capture(
        &self,
        cell: &Cell,
        corner: Corner,
        captures: &[Capture<'_>],
    ) -> Result<Vec<Outcome>, Error> {
        let outcomes = self.backend.capture(cell, corner, captures)?;
        for (c, o) in captures.iter().zip(&outcomes) {
            if !c.load_all_outputs {
                continue;
            }
            let step = matches!(c.data_at_ps, Some((_, None)));
            assert!(step || c.data_at_ps.is_none(), "{c:?}");
            self.decks.borrow_mut().push(EdgeDeck {
                cell: cell.name.clone(),
                step,
                slew_ps: c.clock_ramp_ps * 0.8,
                load_ff: c.load_ff,
                stored: c.data_high,
                supply_fc: o.supply_fc,
                rest_ps: o.rest_ps,
            });
        }
        Ok(outcomes)
    }

    fn assert(
        &self,
        cell: &Cell,
        corner: Corner,
        assertions: &[Assertion<'_>],
    ) -> Result<Vec<Outcome>, Error> {
        self.backend.assert(cell, corner, assertions)
    }
}

impl PowerRecorded<'_> {
    /// The one hold or step deck of `cell` from the stored bit `stored` at
    /// a grid point.
    fn deck(&self, cell: &str, step: bool, stored: bool, slew_ps: f64, load_ff: f64) -> EdgeDeck {
        let decks = self.decks.borrow();
        let found: Vec<_> = decks
            .iter()
            .filter(|d| {
                d.cell == cell
                    && d.step == step
                    && d.stored == stored
                    && d.slew_ps == slew_ps
                    && d.load_ff == load_ff
            })
            .cloned()
            .collect();
        assert_eq!(found.len(), 1, "one deck of {cell} in {:?}", decks);
        found[0].clone()
    }

    /// The current of a resting state of `cell` with the pins inactive, in
    /// amperes.
    fn amperes(&self, cell: &str, enable_high: bool, data_high: bool, state_high: bool) -> f64 {
        let resting = self.resting.borrow();
        let found: Vec<_> = resting
            .iter()
            .filter(|r| {
                r.cell == cell
                    && r.enable_high == enable_high
                    && r.data_high == data_high
                    && r.state_high == state_high
            })
            .map(|r| r.amperes)
            .collect();
        assert_eq!(found.len(), 1, "one resting state of {cell}");
        found[0]
    }

    /// The energy of an edge by the rule the README states, in fJ: the
    /// supply charge times the supply, less the leakage of the physical
    /// state over the rest after the edge, less C·V² for each loaded output
    /// that rises. `opening` selects the measured opening edge, or the
    /// closing edge before it; `rising` is the number of outputs that rise.
    fn energy(&self, deck: &EdgeDeck, opening: bool, rising: usize) -> f64 {
        let volts = SWEEP.corner.voltage;
        let rises = LATCHES
            .iter()
            .find(|l| l.cell == deck.cell)
            .unwrap()
            .opening
            == Rise;
        let (enable_high, bit) = if opening {
            (rises, if deck.step { !deck.stored } else { deck.stored })
        } else {
            (!rises, deck.stored)
        };
        let amperes = self.amperes(&deck.cell, enable_high, bit, bit);
        let index = usize::from(opening);
        deck.supply_fc[index] * volts
            - 1000.0 * volts * amperes * deck.rest_ps[index]
            - rising as f64 * deck.load_ff * volts * volts
    }
}

/// The energy of an `internal_power` group of a pin related to `related`,
/// selected by its condition, `None` for the group without one.
fn group<'a>(
    lib: &'a Library,
    cell: &str,
    pin: &str,
    related: &str,
    when: Option<&str>,
) -> &'a InternalPower {
    let found: Vec<_> = lib
        .cell(cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .internal_power
        .iter()
        .filter(|g| g.related_pin.as_deref() == Some(related) && g.when.as_deref() == when)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "one group of {cell}/{pin} related to {related} with when {when:?}"
    );
    found[0]
}

fn energy(table: &Option<PowerTable>, slew: f64, load: f64) -> f64 {
    table.as_ref().expect("a power table").eval(slew, load)
}

/// The supply charge, in femtocoulombs, of one data edge through the open
/// latch with every output loaded, on a hand-written deck: the data ramps
/// from 100 ps.
fn through_charge(latch: &Latch, data_high: bool, slew: f64, load: f64) -> f64 {
    let (_, open) = levels(latch);
    let ramp_ps = ramp(slew);
    let (from, to) = if data_high { (0.0, 1.2) } else { (1.2, 0.0) };
    let loads: Vec<String> = latch
        .outputs
        .iter()
        .map(|(pin, _, _)| {
            let node = pin.to_lowercase();
            format!("Cload{node} {node} 0 {load}f")
        })
        .collect();
    // As in a data-to-output run, the enable has a source of its own, so
    // the supply charge holds none of its current.
    let body = format!(
        "Ve e 0 {open}\nVd d 0 PWL(0 {from} 100p {from} {}p {to})\n{}\n{}",
        100.0 + ramp_ps,
        latch.outputs[0].2,
        loads.join("\n")
    );
    let end = 100.0 + ramp_ps + SETTLE;
    let text = deck(
        format!("{}, data through, {slew} ps, {load} fF", latch.cell),
        body,
        end,
        &[format!(".meas tran through INTEG i(Vdd) FROM=0p TO={end}p")],
    );
    let log = common::ngspice::run(&text);
    let charge = log
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "through")
                .then(|| value.split_whitespace().next()?.parse::<f64>().ok())?
        })
        .unwrap_or_else(|| panic!("no through in {log}"));
    // The source current is negative while it delivers; fC from C.
    -charge * 1e15
}

/// A hand-written enable cycle of a latch holding its stored bit, on its
/// own timeline: the enable opens the latch at 100 ps to the stored bit,
/// closes it at 1000 ps, opens it again at 1000 ps plus the first rest and
/// a ramp, and closes it once more after the second rest and a ramp, with
/// every output loaded. It measures the supply charge over the closing
/// window, from the start of the closing ramp to the start of the next,
/// and over the opening window likewise.
fn hold_cycle_deck(
    latch: &Latch,
    instance: &str,
    loads: &str,
    stored: bool,
    slew: f64,
    load_ff: f64,
    rests: [f64; 2],
) -> String {
    let (closed, open) = levels(latch);
    let ramp_ps = ramp(slew);
    let q = if stored { 1.2 } else { 0.0 };
    let first_close = 1000.0;
    let reopen = first_close + ramp_ps + rests[0];
    let close_again = reopen + ramp_ps + rests[1];
    let edge = |at: f64, from: f64, to: f64| {
        format!(
            "{}p {} {}p {}",
            at - ramp_ps / 2.0,
            from,
            at + ramp_ps / 2.0,
            to
        )
    };
    let step = STEP.min(ramp_ps / 100.0);
    format!(
        "\
* hand-written hold cycle: {cell}, stored {stored}, {slew} ps, {load_ff} fF
.include models.sp
.include latch.sp
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
Ve e 0 PWL(0 {closed} {} {} {} {})
Vd d 0 {q}
{instance}
{loads}
.meas tran closing INTEG i(Vdd) FROM={}p TO={}p
.meas tran opening INTEG i(Vdd) FROM={}p TO={}p
.tran {step}p {}p 0 {step}p
.end
",
        edge(100.0, closed, open),
        edge(first_close, open, closed),
        edge(reopen, closed, open),
        edge(close_again, open, closed),
        first_close - ramp_ps / 2.0,
        reopen - ramp_ps / 2.0,
        reopen - ramp_ps / 2.0,
        close_again - ramp_ps / 2.0,
        close_again + ramp_ps / 2.0 + SETTLE,
        cell = latch.cell,
    )
}

/// Run a hand-written cycle deck and return its supply charges over the
/// closing and the opening window, in fC, positive when consumed.
fn cycle_charge(deck: &str) -> [f64; 2] {
    let log = common::ngspice::run(deck);
    ["closing", "opening"].map(|name| {
        let reading = log.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == name).then(|| {
                value
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .parse::<f64>()
                    .unwrap()
            })
        });
        // The supply current is negative while the source delivers.
        -reading.expect("the supply integral") * 1e15
    })
}

#[test]
fn ngspice_rejects_a_latch_resting_open_against_its_data_or_a_pin() {
    let lib = Library::from_ast(&parse(RESET_SKELETON).unwrap()).unwrap();
    let cell = lib.cell("LATLRP").unwrap();
    let backend = Ngspice::new("");
    // LATLRP opens while E is low: the preset forces IQ high, the clear
    // low and both together high.
    let state = Rest {
        clock: "E",
        clock_edge: Fall,
        data: "D",
        clock_high: false,
        data_high: true,
        state_high: true,
        clock_ramp_ps: 10.0,
        data_ramp_ps: 10.0,
        resets: vec![("RN", true), ("P", true)],
    };
    for (rest, culprit) in [
        // Open with the pins inactive and the data against the bit.
        (
            Rest {
                data_high: false,
                resets: vec![("RN", true), ("P", false)],
                ..state.clone()
            },
            "stores its data",
        ),
        // Open with the clear alone against the bit.
        (
            Rest {
                resets: vec![("RN", false), ("P", false)],
                ..state.clone()
            },
            "RN",
        ),
        // Open with the preset alone against a low bit.
        (
            Rest {
                state_high: false,
                data_high: false,
                resets: vec![("RN", true), ("P", true)],
                ..state.clone()
            },
            "P",
        ),
        // Open with both asserted at a bit the group does not state.
        (
            Rest {
                state_high: false,
                data_high: false,
                resets: vec![("RN", false), ("P", true)],
                ..state.clone()
            },
            "IQ",
        ),
        // Closed, the clear alone holds the bit low all the same.
        (
            Rest {
                clock_high: true,
                resets: vec![("RN", false), ("P", false)],
                ..state.clone()
            },
            "RN",
        ),
    ] {
        let err = backend
            .resting(cell, SWEEP.corner, &[state.clone(), rest])
            .unwrap_err();
        assert!(
            matches!(&err, Error::Invalid(detail) if detail.contains("LATLRP") && detail.contains(culprit)),
            "{err}"
        );
    }
}

// The power of LATH and LATL: six leakage groups each, the enable groups of
// both edges for each stored bit, the share of an opening edge that
// changes each output, and the data through the open latch; each table
// entry the rule applied to the recorded decks; a holding cycle against a
// hand-written deck of its own; the load of a rising output deducted once;
// and OpenSTA's report_power within tolerance of the tables. Reproduce
// with ngspice on `PATH`, from the workspace root:
//
// ```sh
// cargo test -p chronos-char --test latch_ngspice mos_latch_power_reads_back -- --nocapture
// ```
#[test]
fn mos_latch_power_reads_back_and_a_cycle_matches_an_independent_deck() {
    if !common::ngspice::installed("latch characterization") {
        return;
    }
    let started = Instant::now();
    let recorded = PowerRecorded {
        backend: simulator(SOURCE),
        through: RefCell::default(),
        decks: RefCell::default(),
        resting: RefCell::default(),
    };
    let text = characterize_with_report(SKELETON, &SWEEP, &recorded)
        .unwrap()
        .0;
    eprintln!(
        "characterized LATH and LATL with power in {:.1} s",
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

    // Six resting states per cell, each selected by exactly one condition
    // and holding the recorded current times the supply; an open latch
    // with the bit unequal to its data selects none. The MOS cells leak
    // through gmin alone: picowatts.
    let mut amperes = BTreeMap::new();
    for latch in &LATCHES {
        let pins = lib.cell(latch.cell).unwrap();
        assert_eq!(pins.leakage_power.len(), 6);
        let open = latch.opening == Rise;
        let mut largest = 0.0_f64;
        for e in [false, true] {
            for d in [false, true] {
                for iq in [false, true] {
                    let selected: Vec<_> = pins
                        .leakage_power
                        .iter()
                        .filter(|g| {
                            Expr::parse(g.when.as_deref().unwrap())
                                .unwrap()
                                .eval(&|name: &str| {
                                    Some(match name {
                                        "E" => e,
                                        "D" => d,
                                        "IQ" => iq,
                                        other => panic!("unexpected {other}"),
                                    })
                                })
                        })
                        .collect();
                    if e == open && d != iq {
                        assert!(selected.is_empty(), "{:?} E={e} D={d} IQ={iq}", latch.cell);
                        continue;
                    }
                    let current = recorded.amperes(latch.cell, e, d, iq);
                    assert_eq!(selected.len(), 1, "{} E={e} D={d} IQ={iq}", latch.cell);
                    assert!(
                        (selected[0].value - current * volts).abs()
                            <= 1e-12 * (current * volts).abs(),
                        "{} E={e} D={d} IQ={iq}: {} vs {}",
                        latch.cell,
                        selected[0].value,
                        current * volts
                    );
                    assert!(
                        (1e-13..1e-10).contains(&(current * volts)),
                        "{}: {} W",
                        latch.cell,
                        current * volts
                    );
                    amperes.insert((latch.cell, e, d, iq), current);
                    largest = largest.max(current * volts);
                }
            }
        }
        assert!((pins.cell_leakage_power.unwrap() - largest).abs() <= 1e-12 * largest);
    }

    // Every table entry is the rule applied to the recorded decks: each
    // enable edge while holding, each output's share of the opening edge
    // that changes it, and the data through the open latch.
    for latch in &LATCHES {
        let open = latch.opening == Rise;
        for &slew in SWEEP.slews_ps {
            for &load in SWEEP.loads_ff {
                for stored in [false, true] {
                    let when = if stored { "IQ" } else { "!IQ" };
                    let hold = recorded.deck(latch.cell, false, stored, slew, load);
                    let opened = recorded.energy(&hold, true, 0);
                    let shut = recorded.energy(&hold, false, 0);
                    let g = group(&lib, latch.cell, "E", "E", Some(when));
                    let (rise, fall) = if open { (opened, shut) } else { (shut, opened) };
                    close(
                        energy(&g.rise_power, slew, load),
                        rise,
                        format!("{}/E {when} rise", latch.cell),
                    );
                    close(
                        energy(&g.fall_power, slew, load),
                        fall,
                        format!("{}/E {when} fall", latch.cell),
                    );

                    let step = recorded.deck(latch.cell, true, stored, slew, load);
                    // An output rises when the new bit differs from its
                    // inversion of the state.
                    let rising = |inverting: bool| !stored != inverting;
                    let rises = latch
                        .outputs
                        .iter()
                        .filter(|(_, inverting, _)| rising(*inverting))
                        .count();
                    let changed = recorded.energy(&step, true, rises);
                    let mut sum = opened;
                    for &(output, inverting, _) in latch.outputs {
                        let g = group(&lib, latch.cell, output, "E", None);
                        let table = if rising(inverting) {
                            &g.rise_power
                        } else {
                            &g.fall_power
                        };
                        close(
                            energy(table, slew, load),
                            (changed - opened) / latch.outputs.len() as f64,
                            format!("{}/{output} {when}", latch.cell),
                        );
                        sum += energy(table, slew, load);
                    }
                    close(sum, changed, format!("{} all outputs {when}", latch.cell));
                }
            }
        }
    }

    // The data through the open latch: the whole cell's energy of a data
    // edge with every output loaded, from the data-to-output runs of a latch
    // with one output and from runs of their own with two, shared equally.
    // Each sum is also compared with a hand-written deck.
    for latch in &LATCHES {
        let open = latch.opening == Rise;
        let count = latch.outputs.len();
        let (first, _, _) = latch.outputs[0];
        for &slew in SWEEP.slews_ps {
            for &load in SWEEP.loads_ff {
                for data_high in [false, true] {
                    let input_edge = if data_high { Rise } else { Fall };
                    let through = recorded.through.borrow();
                    let found: Vec<&ThroughReading> = through
                        .iter()
                        .filter(|r| {
                            r.cell == latch.cell
                                && r.output == first
                                && r.all_loaded == (count > 1)
                                && r.slew_ps == slew
                                && r.load_ff == load
                                && r.input_edge == input_edge
                        })
                        .collect();
                    assert_eq!(found.len(), 1, "one reading of {}", latch.cell);
                    let reading = found[0];
                    let rises = latch
                        .outputs
                        .iter()
                        .filter(|(_, inverting, _)| data_high != *inverting)
                        .count() as f64;
                    // The data rests low before a rise and high before a
                    // fall.
                    let before = !data_high;
                    let leak = 1000.0
                        * volts
                        * (amperes[&(latch.cell, open, before, before)] * reading.rest_ps[0]
                            + amperes[&(latch.cell, open, data_high, data_high)]
                                * reading.rest_ps[1]);
                    let cell_fj = reading.supply_fc * volts - leak - rises * load * volts * volts;
                    let mut sum = 0.0;
                    for &(output, inverting, _) in latch.outputs {
                        let g = group(&lib, latch.cell, output, "D", None);
                        let table = if data_high != inverting {
                            &g.rise_power
                        } else {
                            &g.fall_power
                        };
                        close(
                            energy(table, slew, load),
                            cell_fj / count as f64,
                            format!("{}/{output} data {input_edge:?}", latch.cell),
                        );
                        sum += energy(table, slew, load);
                    }
                    let raw = through_charge(latch, data_high, slew, load) * volts;
                    let independent = raw - leak - rises * load * volts * volts;
                    eprintln!(
                        "{} data {input_edge:?} at {slew} ps and {load} fF: \
                         tables {sum:.4} fJ, independent deck \
                         {independent:.4} fJ",
                        latch.cell
                    );
                    assert!(
                        (sum - independent).abs() <= 0.005 * raw.abs(),
                        "{}: tables {sum} vs independent {independent} fJ",
                        latch.cell
                    );
                }
            }
        }
    }

    // The load's share at two loads: a rising opening edge at 8 ps draws
    // 6 fF times V more charge from the supply at 8 fF than at 2 fF, within
    // 8 % (the output inverter's short-circuit current grows with its
    // load), and the correction leaves the internal energy within 20 %: the
    // additional energy of an opening edge is a few femtojoules, so the
    // load-dependent part of it weighs more than in a flip-flop's capture.
    // Both cells have a non-inverting Q, which rises from IQ = 0.
    for latch in &LATCHES {
        let rising_from = false;
        let low = recorded.deck(latch.cell, true, rising_from, 8.0, 2.0);
        let high = recorded.deck(latch.cell, true, rising_from, 8.0, 8.0);
        let raw = |d: &EdgeDeck| d.supply_fc[1] * volts;
        let expected = (8.0 - 2.0) * volts * volts;
        let (inside_low, inside_high) = (
            recorded.energy(&low, true, 1),
            recorded.energy(&high, true, 1),
        );
        eprintln!(
            "{}/Q rising opening at 8 ps: raw {:.4} fJ at 2 fF and {:.4} fJ at 8 fF, \
             difference {:.4} fJ against C·V² {:.4} fJ; internal {:.4} and {:.4} fJ",
            latch.cell,
            raw(&low),
            raw(&high),
            raw(&high) - raw(&low),
            expected,
            inside_low,
            inside_high
        );
        assert!(
            ((raw(&high) - raw(&low) - expected) / expected).abs() < 0.08,
            "{}: {} vs {expected} fJ",
            latch.cell,
            raw(&high) - raw(&low)
        );
        assert!(
            ((inside_high - inside_low) / inside_low).abs() < 0.20,
            "{}: {inside_low} vs {inside_high} fJ",
            latch.cell
        );
    }

    // Compare a holding cycle to the raw supply integral of a hand-written
    // deck with its own timeline, for both enable polarities: the closing
    // and the opening edge of each stored bit. Restore the two post-ramp
    // leakage corrections.
    for latch in &LATCHES {
        let open = latch.opening == Rise;
        let instance = latch.outputs[0].2;
        let loads = match latch.outputs.len() {
            1 => "Cload q 0 {load}f".to_owned(),
            _ => "Cload q 0 {load}f\nCloadqn qn 0 {load}f".to_owned(),
        };
        for &slew in SWEEP.slews_ps {
            for &load in SWEEP.loads_ff {
                for stored in [false, true] {
                    let hold = recorded.deck(latch.cell, false, stored, slew, load);
                    let rests = hold.rest_ps;
                    let deck = hold_cycle_deck(latch, instance, &loads, stored, slew, load, rests)
                        .replace("{load}", &format!("{load}"));
                    let [closing, opening] = cycle_charge(&deck).map(|fc| fc * volts);
                    let when = if stored { "IQ" } else { "!IQ" };
                    let g = group(&lib, latch.cell, "E", "E", Some(when));
                    let (opened, shut) = if open {
                        (
                            energy(&g.rise_power, slew, load),
                            energy(&g.fall_power, slew, load),
                        )
                    } else {
                        (
                            energy(&g.fall_power, slew, load),
                            energy(&g.rise_power, slew, load),
                        )
                    };
                    let leak = |enable_high: bool| {
                        1000.0 * volts * amperes[&(latch.cell, enable_high, stored, stored)]
                    };
                    let tables = shut + leak(!open) * rests[0];
                    eprintln!(
                        "{} closing edge holding {stored} at {slew} ps and {load} fF: restored table {tables:.4} fJ, \
                         supply integral {closing:.4} fJ, difference {:+.4} fJ",
                        latch.cell,
                        tables - closing
                    );
                    assert!(
                        (tables - closing).abs() <= 0.005 * closing.abs(),
                        "{} closing: tables {tables} vs independent {closing} fJ",
                        latch.cell
                    );
                    let tables = opened + leak(open) * rests[1];
                    eprintln!(
                        "{} opening edge holding {stored} at {slew} ps and {load} fF: restored table {tables:.4} fJ, \
                         supply integral {opening:.4} fJ, difference {:+.4} fJ",
                        latch.cell,
                        tables - opening
                    );
                    assert!(
                        (tables - opening).abs() <= 0.005 * opening.abs(),
                        "{} opening: tables {tables} vs independent {opening} fJ",
                        latch.cell
                    );
                }
            }
        }
    }

    check_readme_latch_energies(&lib);
    check_opensta_latch_power(&text, &lib);
}

/// Compare the README's sample power entries with the generated library at
/// 8 ps and 2 fF. Allow 0.01 fJ for rounding and simulator build differences.
fn check_readme_latch_energies(lib: &Library) {
    let readme = include_str!("../README.md");
    for latch in &LATCHES {
        for pin in &lib.cell(latch.cell).unwrap().pins {
            for group in &pin.internal_power {
                let name = match &group.when {
                    Some(when) => format!("{}, `{when}`", pin.name),
                    None => format!(
                        "{}, related to {}",
                        pin.name,
                        group.related_pin.as_deref().unwrap()
                    ),
                };
                let prefix = format!("| {} | {name} | ", latch.cell);
                let rise = energy(&group.rise_power, 8.0, 2.0);
                let fall = energy(&group.fall_power, 8.0, 2.0);
                eprintln!("{prefix}{rise:.4} | {fall:.4} |");
                let row = readme
                    .lines()
                    .find_map(|line| line.strip_prefix(&prefix))
                    .unwrap_or_else(|| panic!("missing README row {prefix}"));
                for ((edge, measured), field) in [("rise", rise), ("fall", fall)]
                    .into_iter()
                    .zip(row.split('|'))
                {
                    let recorded: f64 = field
                        .split_whitespace()
                        .next()
                        .unwrap()
                        .replace('−', "-")
                        .parse()
                        .unwrap();
                    assert!(
                        (recorded - measured).abs() <= 0.01,
                        "README {prefix}{edge}: {recorded} fJ, measured {measured:.4} fJ"
                    );
                }
            }
        }
    }
}

/// The library with one table of LATH's internal energies related to the
/// data on `pin`, in every such group, multiplied by `factor`.
fn scale_lath_data_tables(text: &str, pin: &str, table: &str, factor: f64) -> String {
    // LATH is the first cell of the skeleton, so its pin is the first so named.
    let from = text.find(&format!("pin ({pin}) {{")).expect("the pin");
    let to = text[from + 1..]
        .find("\n    pin (")
        .map_or(text.len(), |i| from + 1 + i);
    let mut groups = text[from..to].split("internal_power () {");
    let mut scaled = groups.next().expect("the pin's head").to_string();
    let mut changed = 0;
    for group in groups {
        scaled += "internal_power () {";
        let header = format!("{table} (power_slew_load) {{");
        let Some(start) = group
            .find(&header)
            .filter(|_| group.trim_start().starts_with("related_pin : \"D\";"))
        else {
            scaled += group;
            continue;
        };
        let end = start + group[start..].find('}').expect("the table's close");
        scaled += &group[..start];
        // Every other piece between quotes is a row of values.
        let rows: Vec<String> = group[start..end]
            .split('"')
            .enumerate()
            .map(|(i, piece)| {
                if i % 2 == 0 {
                    return piece.to_string();
                }
                piece
                    .split(", ")
                    .map(|v| format!("{:e}", v.parse::<f64>().expect("a value") * factor))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .collect();
        scaled += &rows.join("\"");
        scaled += &group[end..];
        changed += 1;
    }
    assert!(changed > 0, "no {table} related to D on {pin}");
    format!("{}{scaled}{}", &text[..from], &text[to..])
}

/// OpenSTA 3.1.0 reads the library and reports the power of a LATH whose
/// enable cycles: with the output at zero activity, the sequential internal
/// power must lie between the measured hold-cycle powers for the two stored
/// bits (it is their mean, the bit being unknown to it); with the output
/// making one transition per cycle, it adds one output edge per cycle from
/// the output's enable-related group, within 2 % for table evaluation and
/// report precision. That estimate is close only because the output's two
/// groups have close means here: the switching output also draws on the
/// group related to the data, so the data's activity and a scaled copy of
/// that group each change the report.
fn check_opensta_latch_power(text: &str, lib: &Library) {
    let executable = std::env::var_os("OPENSTA_BIN")
        .filter(|bin| !bin.is_empty())
        .or_else(|| {
            std::env::var_os("PATH").and_then(|path| {
                std::env::split_paths(&path)
                    .map(|dir| dir.join("sta"))
                    .find(|candidate| candidate.is_file())
                    .map(|path| path.into_os_string())
            })
        });
    let Some(executable) = executable else {
        eprintln!("skipping latch report_power: no sta executable; set OPENSTA_BIN");
        return;
    };
    let dir = std::env::temp_dir().join(format!("chronos-latch-power-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let liberty = dir.join("latches.lib");
    let verilog = dir.join("top.v");
    let tcl = dir.join("power.tcl");
    std::fs::write(&liberty, text).unwrap();
    std::fs::write(
        &verilog,
        "module top (e, d, q); input e, d; output q; LATH u1 (.E(e), .D(d), .Q(q)); endmodule\n",
    )
    .unwrap();
    // Sequential internal and switching power under the given activities.
    let report_power = |liberty: &std::path::Path, activity: &str| {
        std::fs::write(&tcl, format!(
            "read_liberty {{{}}}\nread_verilog {{{}}}\nlink_design top\ncreate_clock -period 2000 [get_ports e]\nset_clock_transition 8 [get_clocks *]\nset_load 2 [get_ports q]\n{activity}\nreport_power -digits 8\n",
            liberty.display(), verilog.display()
        )).unwrap();
        let output = std::process::Command::new(&executable)
            .args(["-no_init", "-no_splash", "-exit"])
            .arg(&tcl)
            .output()
            .unwrap();
        let report = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        eprintln!("{report}");
        assert!(output.status.success(), "{report}");
        assert!(
            !report.lines().any(|line| {
                let line = line.to_ascii_lowercase();
                line.trim_start().starts_with("error")
                    || line.contains("[error")
                    || line.trim_start().starts_with("warning")
            }),
            "{report}"
        );
        report
            .lines()
            .find_map(|line| {
                let mut columns = line.split_whitespace();
                (columns.next()? == "Sequential").then(|| {
                    let internal = columns.next().unwrap().parse::<f64>().unwrap();
                    let switching = columns.next().unwrap().parse::<f64>().unwrap();
                    (internal, switching)
                })
            })
            .unwrap_or_else(|| {
                panic!("sequential internal and switching power in watts:\n{report}")
            })
    };
    let (held, switching) = report_power(
        &liberty,
        "set_case_analysis 0 [get_ports d]\nset_power_activity -pins [get_pins u1/Q] -activity 0 -duty 0",
    );
    // A data that toggles every cycle draws on the data pin's own groups
    // while the output is held at zero activity. A rise and a fall of the
    // closed latch nearly return each other's energy, so the report barely
    // moves; scaling the rise tables alone shows that they are read.
    let data_activity = "set_power_activity -pins [get_pins u1/D] -activity 1 -duty 0.5\nset_power_activity -pins [get_pins u1/Q] -activity 0 -duty 0";
    let (data_toggling, _) = report_power(&liberty, data_activity);
    let pin_scaled = dir.join("pin_scaled.lib");
    std::fs::write(
        &pin_scaled,
        scale_lath_data_tables(text, "D", "rise_power", 1000.0),
    )
    .unwrap();
    let (data_pin_scaled, _) = report_power(&pin_scaled, data_activity);
    let q_toggles = "set_power_activity -pins [get_pins u1/Q] -activity 1 -duty 0.5";
    let (toggling, _) = report_power(&liberty, q_toggles);
    // With Q switching, tell its two groups apart: give the data's activity,
    // and scale the group related to the data alone.
    let (both_toggling, _) = report_power(
        &liberty,
        &format!("set_power_activity -pins [get_pins u1/D] -activity 1 -duty 0.5\n{q_toggles}"),
    );
    let scaled = dir.join("scaled.lib");
    let both = scale_lath_data_tables(text, "Q", "rise_power", 100.0);
    let both = scale_lath_data_tables(&both, "Q", "fall_power", 100.0);
    std::fs::write(&scaled, both).unwrap();
    let (data_scaled, _) = report_power(&scaled, q_toggles);
    eprintln!(
        "OpenSTA toggling LATH: {toggling:.8e} W; with D activity {both_toggling:.8e} W; \
         with Q's D-related tables times 100 {data_scaled:.8e} W"
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(switching, 0.0, "a held output has no switching power");
    // The enable pin is an input, so its table is evaluated at the first
    // load point; one cycle of 2 ns.
    let watts = |femtojoules: f64| femtojoules * 1e-15 / 2e-9;
    let cycle = |when: &str| {
        let g = group(lib, "LATH", "E", "E", Some(when));
        energy(&g.rise_power, 8.0, 2.0) + energy(&g.fall_power, 8.0, 2.0)
    };
    let (low, high) = (cycle("!IQ"), cycle("IQ"));
    eprintln!(
        "OpenSTA held LATH: {held:.8e} W; table cycle powers {:.8e}, {:.8e} W, mean {:.8e} W",
        watts(low),
        watts(high),
        watts((low + high) / 2.0)
    );
    assert!(
        held >= watts(low.min(high)) * 0.98 && held <= watts(low.max(high)) * 1.02,
        "reported {held} W, one hold cycle must be between {} and {} W",
        watts(low),
        watts(high)
    );
    assert!(
        ((data_toggling - held) / held).abs() <= 0.001,
        "a toggling data alone moves the report: {data_toggling} vs {held} W"
    );
    eprintln!(
        "OpenSTA held LATH with D activity {data_toggling:.8e} W; \
         with D's rise tables times 1000 {data_pin_scaled:.8e} W"
    );
    // One data transition per cycle, rise and fall in turn, in each of the
    // two states of the closed latch that a condition names.
    let pin_edges = ["!E&!IQ", "!E&IQ"].map(|when| {
        let g = group(lib, "LATH", "D", "D", Some(when));
        (1000.0 * energy(&g.rise_power, 8.0, 2.0) + energy(&g.fall_power, 8.0, 2.0)) / 2.0
    });
    eprintln!(
        "D pin groups, scaled: {:.8e}, {:.8e} W per transition a cycle",
        watts(pin_edges[0]),
        watts(pin_edges[1])
    );
    assert!(
        data_pin_scaled < held * 0.99,
        "the data pin's groups are not read: {data_pin_scaled} vs {held} W"
    );
    // A Q that toggles every cycle adds one output edge per cycle, rise
    // and fall in turn, to the enable's mean over both stored bits.
    let q = group(lib, "LATH", "Q", "E", None);
    let edge = (energy(&q.rise_power, 8.0, 2.0) + energy(&q.fall_power, 8.0, 2.0)) / 2.0;
    let expected = watts((low + high) / 2.0 + edge);
    eprintln!(
        "OpenSTA toggling LATH: {toggling:.8e} W; tables {expected:.8e} W (enable mean + one Q edge per cycle)"
    );
    assert!(
        (toggling - expected).abs() <= 0.02 * expected,
        "reported {toggling} W for a toggling Q, the tables give {expected} W"
    );
    assert!(
        ((both_toggling - toggling) / toggling).abs() > 0.001,
        "the data's activity changes nothing while Q switches: {both_toggling} W"
    );
    assert!(
        data_scaled > 2.0 * toggling,
        "a switching Q does not draw on the data-related group: {data_scaled} W"
    );
}

// A resistor loads the enable of a LATH, so a high enable draws current for
// as long as a run lasts. The enable is not fed by the supply in the resting
// decks, so it must not be in the data runs either: the energy of a data
// edge is that of the cell without the resistor, at any settling time.
#[test]
fn a_tied_high_pin_s_current_stays_out_of_the_data_energy() {
    if !common::ngspice::installed("latch characterization") {
        return;
    }
    let skeleton = format!(
        "{}}}\n",
        &SKELETON[..SKELETON.find("  cell (LATL)").expect("LATL")]
    );
    let plain = format!(
        ".include tests/data/models.sp\n{}",
        include_str!("data/latch.sp")
    );
    let loaded = plain.replacen(".ends LATH\n", "Renable E VSS 100k\n.ends LATH\n", 1);
    assert_ne!(plain, loaded);
    let energies = |source: &str, settle_ps: f64| {
        let backend = Ngspice {
            step_ps: STEP,
            settle_ps,
            ..Ngspice::new(source)
        };
        let (text, _) = characterize_with_report(&skeleton, &SWEEP, &backend).unwrap();
        let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
        let through = group(&lib, "LATH", "Q", "D", None);
        [&through.rise_power, &through.fall_power].map(|table| energy(table, 8.0, 2.0))
    };
    let reference = energies(&plain, 400.0);
    for settle_ps in [400.0, 800.0] {
        let measured = energies(&loaded, settle_ps);
        eprintln!("settle {settle_ps} ps: {measured:?} fJ, unloaded {reference:?} fJ");
        for (measured, reference) in measured.into_iter().zip(reference) {
            // 400 ps of the resistor's 14.4 uW would be 5.76 fJ.
            assert!(
                (measured - reference).abs() <= 0.1,
                "settle {settle_ps} ps: {measured} fJ, unloaded {reference} fJ"
            );
        }
    }
}

// The rest after the measured edge of a hand-written input deck, in ps, and
// the tail of it over which the deck averages the current of the new state.
const INPUT_REST: f64 = 1000.0;
const INPUT_TAIL: f64 = 300.0;
// A table entry and the hand-written deck may differ by this much, in fJ.
const INPUT_TOLERANCE: f64 = 0.05;

/// The energy in fJ of one edge of the input `pin` of a latch from the state
/// `levels` (every other input and the stored bit), on a hand-written deck
/// of its own timeline. With the data at the stored bit, the enable opens at
/// 100 ps, closes at 300 ps and, for a state with the latch open, opens
/// again at 500 ps; the data takes its level at 700 ps; the measured ramp
/// starts at 1500 ps. An asynchronous pin that is not switching holds its
/// level throughout. The energy is the supply integral from the start of
/// the ramp less the current at the end of the run over the rest after the
/// ramp. No output may leave its rail in that window.
#[allow(clippy::too_many_arguments)]
fn input_edge_energy(
    file: &str,
    cell: &str,
    opens_high: bool,
    pin: &str,
    rises: bool,
    levels: &BTreeMap<String, bool>,
    slew: f64,
    load: f64,
) -> f64 {
    let volts = SWEEP.corner.voltage;
    let ramp_ps = ramp(slew);
    let v = |high: bool| if high { volts } else { 0.0 };
    let (before, after) = (v(!rises), v(rises));
    let (closed, open) = (v(!opens_high), v(opens_high));
    let state = v(levels["IQ"]);
    let (at, end) = (1500.0, 1500.0 + ramp_ps + INPUT_REST);
    let point = |at: f64, from: f64, to: f64| format!("{at}p {from} {}p {to}", at + ramp_ps);
    let measured = point(at, before, after);
    // The enable's level in the state, or before its measured edge.
    let enable_level = if pin == "E" { !rises } else { levels["E"] };
    let mut enable = vec![
        format!("0 {closed}"),
        point(100.0, closed, open),
        point(300.0, open, closed),
    ];
    if v(enable_level) == open {
        enable.push(point(500.0, closed, open));
    }
    if pin == "E" {
        enable.push(measured.clone());
    }
    let data_level = v(if pin == "D" { !rises } else { levels["D"] });
    let mut data = vec![format!("0 {state}"), point(700.0, state, data_level)];
    if pin == "D" {
        data.push(measured.clone());
    }
    let mut sources = format!(
        "Ve e 0 PWL({})\nVd d 0 PWL({})\n",
        enable.join(" "),
        data.join(" ")
    );
    // The terminals of each fixture cell, then the supplies.
    let (nodes, outputs): (&str, &[&str]) = match cell {
        "LATH" => ("e d q", &["q"]),
        "LATL" => ("d e q qn", &["q", "qn"]),
        "LATHR" => ("e d rn q", &["q"]),
        "LATLRP" => ("d rn e p q qn", &["q", "qn"]),
        other => panic!("unexpected {other}"),
    };
    for (name, node) in [("RN", "rn"), ("P", "p")] {
        if !nodes.split(' ').any(|n| n == node) {
            continue;
        }
        if pin == name {
            sources += &format!("V{node} {node} 0 PWL(0 {before} {measured})\n");
        } else {
            sources += &format!("V{node} {node} 0 {}\n", v(levels[name]));
        }
    }
    let loads: String = outputs
        .iter()
        .map(|node| format!("Cload{node} {node} 0 {load}f\n"))
        .collect();
    let mut measures = vec![
        format!(".meas tran supply INTEG i(Vdd) FROM={at}p TO={end}p"),
        format!(
            ".meas tran rest AVG i(Vdd) FROM={}p TO={end}p",
            end - INPUT_TAIL
        ),
    ];
    for node in outputs {
        measures.push(format!(
            ".meas tran min{node} MIN v({node}) FROM={at}p TO={end}p"
        ));
        measures.push(format!(
            ".meas tran max{node} MAX v({node}) FROM={at}p TO={end}p"
        ));
    }
    let step = (ramp_ps / 100.0).max(STEP).min(ramp_ps / 40.0);
    let text = format!(
        "* hand-written input edge: {cell} {pin} rises={rises} {levels:?}, {slew} ps, {load} fF
.include models.sp
.include {file}
.temp 25
.options reltol=1e-5
Vdd v 0 {volts}
{sources}X {nodes} v 0 {cell}
{loads}.tran {step}p {end}p 0 {step}p
{}
.end
",
        measures.join("\n")
    );
    let log = common::ngspice::run(&text);
    let read = |name: &str| {
        log.lines()
            .find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == name)
                    .then(|| value.split_whitespace().next()?.parse::<f64>().ok())?
            })
            .unwrap_or_else(|| panic!("no {name} in {log}"))
    };
    for node in outputs {
        // Each output stays on one side of half the supply.
        let (min, max) = (read(&format!("min{node}")), read(&format!("max{node}")));
        assert!(
            max < volts / 2.0 || min > volts / 2.0,
            "{cell} {pin} rises={rises} {levels:?}: {node} moved, {min}..{max} V"
        );
    }
    // The supply current is negative while the source delivers; fJ from C.
    -(read("supply") - read("rest") * INPUT_REST * 1e-12) * volts * 1e15
}

/// The levels a `when` condition states, by name.
fn stated(when: &str) -> BTreeMap<String, bool> {
    when.split('&')
        .map(|term| {
            (
                term.trim_start_matches('!').to_owned(),
                !term.starts_with('!'),
            )
        })
        .collect()
}

// Every entry of the data, clear, preset and enable groups of the edges
// that move no output, for latches with no asynchronous pin, a clear, and a
// clear and a preset, in both enable polarities: each against a
// hand-written deck of its own, built from the group's pin, condition and
// edge. Reproduce with ngspice on `PATH`, from the workspace root:
//
// ```sh
// cargo test -p chronos-char --test latch_ngspice mos_latch_input_edges -- --nocapture
// ```
#[test]
fn mos_latch_input_edges_match_hand_written_decks() {
    if !common::ngspice::installed("latch characterization") {
        return;
    }
    // The number of groups on each input pin, by cell.
    let expected: [(&str, &[(&str, usize)]); 4] = [
        ("LATH", &[("E", 0), ("D", 2)]),
        ("LATL", &[("D", 2), ("E", 0)]),
        ("LATHR", &[("E", 2), ("D", 4), ("RN", 3)]),
        ("LATLRP", &[("D", 8), ("RN", 7), ("E", 6), ("P", 3)]),
    ];
    for (skeleton, source, file) in [
        (SKELETON, SOURCE, "latch.sp"),
        (RESET_SKELETON, RESET_SOURCE, "latch_reset.sp"),
    ] {
        let (text, _) = characterize_with_report(skeleton, &SWEEP, &simulator(source)).unwrap();
        let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
        for (cell, pins) in expected {
            let Some(found) = lib.cell(cell) else {
                continue;
            };
            let opens_high = matches!(cell, "LATH" | "LATHR");
            for &(pin, count) in pins {
                // The enable's stored-bit groups leave the data out.
                let groups: Vec<&InternalPower> = found
                    .pin(pin)
                    .unwrap()
                    .internal_power
                    .iter()
                    .filter(|g| pin != "E" || stated(g.when.as_deref().unwrap()).contains_key("D"))
                    .collect();
                eprintln!("{cell}/{pin}: {} groups", groups.len());
                assert_eq!(groups.len(), count, "{cell}/{pin}");
                for g in groups {
                    assert_eq!(g.related_pin.as_deref(), Some(pin));
                    let when = g.when.as_deref().unwrap();
                    let levels = stated(when);
                    let mut worst = 0.0_f64;
                    for &slew in SWEEP.slews_ps {
                        for &load in SWEEP.loads_ff {
                            for rises in [true, false] {
                                let table = if rises { &g.rise_power } else { &g.fall_power };
                                let found = energy(table, slew, load);
                                let deck = input_edge_energy(
                                    file, cell, opens_high, pin, rises, &levels, slew, load,
                                );
                                worst = worst.max((found - deck).abs());
                                if slew == 8.0 && load == 2.0 {
                                    eprintln!(
                                        "{cell}/{pin} `{when}` rises={rises}: table {found:.4} fJ, \
                                         deck {deck:.4} fJ"
                                    );
                                }
                                assert!(
                                    (found - deck).abs() <= INPUT_TOLERANCE,
                                    "{cell}/{pin} `{when}` rises={rises} at {slew} ps and {load} fF: \
                                     table {found} vs deck {deck} fJ"
                                );
                            }
                        }
                    }
                    eprintln!("{cell}/{pin} `{when}`: worst difference {worst:.5} fJ");
                }
            }
        }
    }
}
