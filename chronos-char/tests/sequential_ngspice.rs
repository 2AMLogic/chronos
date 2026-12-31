//! Flip-flops built from ngspice's built-in MOS models with original
//! parameters, characterized live, without an asynchronous reset, with one,
//! and with both a clear and a preset. Each reported margin is confirmed by
//! separate hand-written decks at one resolution on either side of it, and
//! each delay and transition from the assertion of a reset against a
//! hand-written deck of its own.

mod common;

use chronos::liberty::{
    parse, Cell, Expr, InternalPower, Library, PowerTable, Table, TimingArc, TimingSense,
    TimingType,
};
use chronos::sta::Transition::{self, Fall, Rise};
use chronos_char::{
    characterize, characterize_with_report, Assertion, Capture, Check, Corner, Error, Limits,
    Measurement, Ngspice, Outcome, Reset, Rest, SetupHold, Simulator, Stimulus, Sweep, Toggle,
    Toggled,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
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
const BOTH_SKELETON: &str = include_str!("data/flops_both.lib");
const BOTH_SOURCE: &str = ".include tests/data/models.sp\n.include tests/data/flops_both.sp";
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
    asserted: None,
    assert_at_ps: 825.0,
    ramp_ps: 10.0,
    horizon_ps: 830.0,
    clock_ramp_ps: 40.0,
    load_ff: 2.0,
    load_all_outputs: false,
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

// The power decks leave at least 2 ns for charge relaxation.
const POWER_SETTLED_PS: f64 = 2000.0;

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
/// releases on, the level of Q while the reset holds, its subcircuit file
/// and instance in a hand-written deck, the other asynchronous pin of a
/// cell with both, held at its inactive level in those decks, and each
/// output with the edge the assertion drives it to.
#[derive(Debug)]
struct ResetFlop {
    cell: &'static str,
    pin: &'static str,
    asserted: f64,
    rising: bool,
    release: Transition,
    reset_q_high: bool,
    file: &'static str,
    instance: &'static str,
    other: Option<(&'static str, f64)>,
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
        file: "flops_reset.sp",
        instance: "X ck d rst q v 0 DFFRN",
        other: None,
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
        file: "flops_reset.sp",
        instance: "X d ck rst q qn v 0 DFFNP",
        other: None,
        outputs: &[("Q", Rise), ("QN", Fall)],
    },
];

// The pins of DFFRP, a rising-edge flip-flop with an active-low clear and
// an active-high preset, each measured with the other held inactive.
const BOTH_PINS: [ResetFlop; 2] = [
    ResetFlop {
        cell: "DFFRP",
        pin: "RN",
        asserted: 0.0,
        rising: true,
        release: Rise,
        reset_q_high: false,
        file: "flops_both.sp",
        instance: "X ck d rst other q qn v 0 DFFRP",
        other: Some(("P", 0.0)),
        outputs: &[("Q", Fall), ("QN", Rise)],
    },
    ResetFlop {
        cell: "DFFRP",
        pin: "P",
        asserted: 1.2,
        rising: true,
        release: Fall,
        reset_q_high: true,
        file: "flops_both.sp",
        instance: "X ck d other rst q qn v 0 DFFRP",
        other: Some(("RN", 1.2)),
        outputs: &[("Q", Rise), ("QN", Fall)],
    },
];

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
    let log = common::ngspice::run(deck);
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
    // The characterizer reads the final level a settling time after a
    // horizon one settled margin and the release ramp past the edge.
    let end = 700.0 + SETTINGS.settled_ps + release_ramp + simulator().settle_ps;
    format!(
        "\
* hand-written reset check: {}, {}, margin {margin} ps
.include models.sp
.include {}
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
Vck ck 0 PWL(0 {inactive} {clock})
Vd d 0 {data}
Vrst rst 0 PWL(0 {} {})
{}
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
        flop.file,
        flop.asserted,
        edge(release_at, flop.asserted, released, release_ramp),
        other(flop),
        flop.instance,
        end - 0.1
    )
}

// The source holding the other asynchronous pin of a flip-flop with both at
// its inactive level in a hand-written deck, if it has one.
fn other(flop: &ResetFlop) -> String {
    flop.other
        .map_or_else(String::new, |(_, level)| format!("Vother other 0 {level}"))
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
.include {}
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
Vck ck 0 PWL(0 {inactive} {clock})
Vd d 0 {data}
Vrst rst 0 PWL(0 {released} {})
{}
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
        flop.file,
        edge(1000.0, released, flop.asserted, ramp_ps),
        other(flop),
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

// The internal energy of one assertion by a hand-written deck, in fJ. Every
// output carries `load_ff`, and the reset asserts long after the clock
// returned. The supply charge from the start of the ramp to the end of the
// run, times the supply, is corrected by the leakage this deck reads over
// its own last nanosecond, and by C·V² for each output that rises.
fn hand_assertion_energy(flop: &ResetFlop, ramp_ps: f64, load_ff: f64) -> f64 {
    let (inactive, active) = if flop.rising { (0.0, 1.2) } else { (1.2, 0.0) };
    let data = if flop.reset_q_high { 0.0 } else { 1.2 };
    let released = 1.2 - flop.asserted;
    let (start, ramp_end) = (2000.0, 2000.0 + ramp_ps);
    let end = ramp_end + 4000.0;
    let edge = |at: f64, from: f64, to: f64| {
        let width = ramp(32.0);
        format!("{}p {from} {}p {to}", at - width / 2.0, at + width / 2.0)
    };
    let loads: String = flop
        .outputs
        .iter()
        .map(|(output, _)| {
            let node = output.to_lowercase();
            format!("Cload{node} {node} 0 {load_ff}f\n")
        })
        .collect();
    let log = common::ngspice::run(&format!(
        "\
* hand-written assertion energy: {}/{}, ramp {ramp_ps} ps, load {load_ff} fF
.include models.sp
.include {}
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
Vck ck 0 PWL(0 {inactive} {} {})
Vd d 0 {data}
Vrst rst 0 PWL(0 {released} {start}p {released} {ramp_end}p {})
{}
{}
{loads}.tran 0.2p {end}p 0 0.2p
.meas tran charge INTEG i(Vdd) FROM={start}p TO={end}p
.meas tran leak AVG i(Vdd) FROM={}p TO={end}p
.end
",
        flop.cell,
        flop.pin,
        flop.file,
        edge(100.0, inactive, active),
        edge(400.0, active, inactive),
        flop.asserted,
        other(flop),
        flop.instance,
        end - 1000.0
    ));
    let reading = |name: &str| {
        log.lines()
            .find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == name)
                    .then(|| value.split_whitespace().next()?.parse::<f64>().ok())?
            })
            .unwrap_or_else(|| panic!("no {name} in {log}"))
    };
    // The supply current is negative while the source delivers.
    let supply_fj = -reading("charge") * 1e15 * 1.2;
    let leakage_fj = -reading("leak") * 1.2 * (end - ramp_end) * 1000.0;
    let rising = flop.outputs.iter().filter(|(_, e)| *e == Rise).count();
    supply_fj - leakage_fj - rising as f64 * load_ff * 1.2 * 1.2
}

// The groups of one pin's assertion on the outputs: the table of each
// output's edge alone, equal shares whose sum is the energy of the event.
// The tolerance is far below the C·V² of the smallest load, 2.88 fJ at
// 2 fF, which an omitted, misplaced or repeated load correction would miss
// by.
fn check_assertion_energy(lib: &Library, flop: &ResetFlop) {
    const TOLERANCE_FJ: f64 = 0.1;
    let cell = lib.cell(flop.cell).unwrap();
    for &slew in SWEEP.slews_ps {
        for &load in SWEEP.loads_ff {
            let shares: Vec<f64> = flop
                .outputs
                .iter()
                .map(|&(output, output_edge)| {
                    let groups: Vec<_> = cell
                        .pin(output)
                        .unwrap()
                        .internal_power
                        .iter()
                        .filter(|g| g.related_pin.as_deref() == Some(flop.pin) && g.when.is_none())
                        .collect();
                    let [group] = groups.as_slice() else {
                        panic!("{}/{output} {}: {groups:?}", flop.cell, flop.pin)
                    };
                    assert!(group.when.is_none());
                    let (table, absent) = if output_edge == Rise {
                        (&group.rise_power, &group.fall_power)
                    } else {
                        (&group.fall_power, &group.rise_power)
                    };
                    assert!(absent.is_none(), "{group:?}");
                    let found = energy(table, slew, load);
                    assert!(found.is_finite());
                    found
                })
                .collect();
            assert!(shares.iter().all(|&share| share == shares[0]));
            let sum: f64 = shares.iter().sum();
            let reference = hand_assertion_energy(flop, ramp(slew), load);
            eprintln!(
                "{}/{} slew {slew} load {load}: tables {sum:.4} fJ, hand-written {reference:.4} fJ ({:+.4})",
                flop.cell,
                flop.pin,
                sum - reference
            );
            assert!(
                (sum - reference).abs() <= TOLERANCE_FJ,
                "{}/{} at slew {slew} and load {load}: {sum} vs {reference} fJ",
                flop.cell,
                flop.pin
            );
        }
    }
}

// Invalid controls must be caught before even listing the first deck. The
// empty source cannot simulate the valid first request in each batch.
#[test]
fn ngspice_rejects_invalid_assertion_controls_before_simulation() {
    let lib = Library::from_ast(&parse(BOTH_SKELETON).unwrap()).unwrap();
    let cell = lib.cell("DFFRP").unwrap();
    let backend = Ngspice::new("");
    for (pin, second, diagnostic) in [
        (
            "TYPO",
            Some(("P", true)),
            "TYPO is not a declared clear or preset pin",
        ),
        (
            "RN",
            Some(("TYPO", true)),
            "TYPO is not a declared clear or preset pin",
        ),
        ("RN", Some(("RN", false)), "repeated asynchronous pin RN"),
        ("D", None, "D is not a declared clear or preset pin"),
        ("RN", Some(("P", false)), "active polarity of P"),
    ] {
        let invalid = Assertion {
            pin,
            asserted: second,
            ..CLEAR_ASSERTION
        };
        let err = backend
            .assert(cell, SWEEP.corner, &[CLEAR_ASSERTION, invalid])
            .unwrap_err();
        assert!(
            matches!(&err, Error::Invalid(detail) if detail.contains("DFFRP") && detail.contains(diagnostic)),
            "{err}"
        );
    }
    // The secondary preset needs its own source even when the request
    // assigns another role to that same input.
    let both = Assertion {
        asserted: Some(("P", true)),
        ..CLEAR_ASSERTION
    };
    for (clock, data, output, diagnostic) in [
        ("CK", "P", "Q", "data shares asynchronous pin P"),
        ("RN", "D", "Q", "clock shares asynchronous pin RN"),
        ("CK", "D", "P", "output shares asynchronous pin P"),
        ("D", "D", "Q", "clock and data share pin D"),
        ("CK", "D", "D", "output pin D must have direction Output"),
        (
            "CK",
            "MISSING",
            "Q",
            "data pin MISSING must have direction Input",
        ),
    ] {
        let invalid = Assertion {
            clock,
            data,
            output,
            ..both
        };
        let err = backend
            .assert(cell, SWEEP.corner, &[both, invalid])
            .unwrap_err();
        assert!(
            matches!(&err, Error::Invalid(detail) if detail.contains("DFFRP") && detail.contains(diagnostic)),
            "{err}"
        );
    }
    // A caller can also supply a cell assembled in memory. The ff group
    // names RN, but the pin list has no terminal for the source to drive.
    let mut missing_input = cell.clone();
    missing_input.pins.retain(|pin| pin.name != "RN");
    let err = backend
        .assert(&missing_input, SWEEP.corner, &[CLEAR_ASSERTION])
        .unwrap_err();
    assert!(
        matches!(&err, Error::Invalid(detail) if detail.contains("DFFRP") && detail.contains("RN")),
        "{err}"
    );
}

#[test]
fn ngspice_rejects_invalid_capture_controls_before_simulation() {
    let lib = Library::from_ast(&parse(BOTH_SKELETON).unwrap()).unwrap();
    let cell = lib.cell("DFFRP").unwrap();
    let backend = Ngspice::new("");
    let capture = Capture {
        clock: "CK",
        data: "D",
        output: "Q",
        clock_edge: Rise,
        output_edge: Rise,
        clock_at_ps: [20.0, 100.0, 200.0],
        data_high: true,
        data_at_ps: None,
        horizon_ps: 260.0,
        clock_ramp_ps: 10.0,
        clock_return_ramp_ps: 10.0,
        data_ramp_ps: 10.0,
        load_ff: 2.0,
        load_all_outputs: false,
        rise_v: 0.6,
        fall_v: 0.6,
        output_v: 0.6,
        slew_from_v: 0.12,
        slew_to_v: 1.08,
        reset: None,
    };
    let invalid = Capture {
        reset: Some(Reset::Asserted {
            pin: "TYPO",
            active_high: true,
        }),
        ..capture
    };
    let err = backend
        .capture(cell, SWEEP.corner, &[capture, invalid])
        .unwrap_err();
    assert!(
        matches!(&err, Error::Invalid(detail) if detail.contains("DFFRP") && detail.contains("TYPO")),
        "{err}"
    );
    // Even an implicitly inactive control must keep its terminal.
    let invalid = Capture {
        data: "RN",
        ..capture
    };
    let err = backend
        .capture(cell, SWEEP.corner, &[capture, invalid])
        .unwrap_err();
    assert!(
        matches!(&err, Error::Invalid(detail) if detail.contains("DFFRP") && detail.contains("RN")),
        "{err}"
    );
}

// A declared control the deck cannot drive would be grounded, which asserts
// an active-low clear under a request that never mentions it.
#[test]
fn ngspice_rejects_an_unreadable_control_that_no_request_names() {
    let backend = Ngspice::new("");
    let capture = Capture {
        clock: "CK",
        data: "D",
        output: "Q",
        clock_edge: Rise,
        output_edge: Rise,
        clock_at_ps: [20.0, 100.0, 200.0],
        data_high: true,
        data_at_ps: None,
        horizon_ps: 260.0,
        clock_ramp_ps: 10.0,
        clock_return_ramp_ps: 10.0,
        data_ramp_ps: 10.0,
        load_ff: 2.0,
        load_all_outputs: false,
        rise_v: 0.6,
        fall_v: 0.6,
        output_v: 0.6,
        slew_from_v: 0.12,
        slew_to_v: 1.08,
        reset: None,
    };
    let preset_only = Assertion {
        pin: "P",
        active_high: true,
        asserted: None,
        ..CLEAR_ASSERTION
    };
    for (clear, diagnostic) in [
        ("!(RN & RN)", "expected clear of DFFRP to name one pin"),
        ("P'", "to name two pins"),
    ] {
        let skeleton = BOTH_SKELETON.replace("clear : \"RN'\"", &format!("clear : \"{clear}\""));
        assert_ne!(skeleton, BOTH_SKELETON);
        let lib = Library::from_ast(&parse(&skeleton).unwrap()).unwrap();
        let cell = lib.cell("DFFRP").unwrap();
        for err in [
            backend.capture(cell, SWEEP.corner, &[capture]).unwrap_err(),
            backend
                .assert(cell, SWEEP.corner, &[preset_only])
                .unwrap_err(),
        ] {
            assert!(
                matches!(&err, Error::Invalid(detail) if detail.contains(diagnostic)),
                "{clear}: {err}"
            );
        }
    }
    // A cell assembled in memory can lack the terminal the group names.
    let lib = Library::from_ast(&parse(BOTH_SKELETON).unwrap()).unwrap();
    let mut cell = lib.cell("DFFRP").unwrap().clone();
    cell.pins.retain(|pin| pin.name != "RN");
    let err = backend
        .assert(&cell, SWEEP.corner, &[preset_only])
        .unwrap_err();
    assert!(
        matches!(&err, Error::Invalid(detail) if detail.contains("to name an input pin, not RN")),
        "{err}"
    );
}

#[test]
fn ngspice_rejects_invalid_resting_controls_before_simulation() {
    let lib = Library::from_ast(&parse(BOTH_SKELETON).unwrap()).unwrap();
    let cell = lib.cell("DFFRP").unwrap();
    let backend = Ngspice::new("");
    let state = Rest {
        clock: "CK",
        data: "D",
        clock_edge: Rise,
        clock_high: false,
        data_high: true,
        state_high: true,
        clock_ramp_ps: 10.0,
        data_ramp_ps: 10.0,
        resets: vec![("RN", true), ("P", false)],
    };
    for (resets, culprit) in [
        (vec![("RN", true), ("TYPO", false)], "TYPO"),
        (vec![("RN", true), ("RN", false)], "RN"),
        (vec![("P", false)], "RN"),
    ] {
        let invalid = Rest {
            resets,
            ..state.clone()
        };
        let err = backend
            .resting(cell, SWEEP.corner, &[state.clone(), invalid])
            .unwrap_err();
        assert!(
            matches!(&err, Error::Invalid(detail) if detail.contains("DFFRP") && detail.contains(culprit)),
            "{err}"
        );
    }
    let invalid = Rest {
        clock: "P",
        ..state.clone()
    };
    let err = backend
        .resting(cell, SWEEP.corner, &[state, invalid])
        .unwrap_err();
    assert!(
        matches!(&err, Error::Invalid(detail) if detail.contains("clock shares asynchronous pin P")),
        "{err}"
    );
}

#[test]
fn resting_with_both_controls_requires_the_declared_bit_and_output_levels() {
    if !common::ngspice::installed("flip-flop characterization") {
        return;
    }
    let lib = Library::from_ast(&parse(BOTH_SKELETON).unwrap()).unwrap();
    let cell = lib.cell("DFFRP").unwrap();
    let backend = Ngspice::new(BOTH_SOURCE);
    let preset_wins = Rest {
        clock: "CK",
        data: "D",
        clock_edge: Rise,
        clock_high: false,
        data_high: false,
        state_high: true,
        clock_ramp_ps: 10.0,
        data_ramp_ps: 10.0,
        resets: vec![("RN", false), ("P", true)],
    };
    let valid = std::slice::from_ref(&preset_wins);
    let current = backend.resting(cell, SWEEP.corner, valid).unwrap();
    assert!(matches!(&current[..], [amps] if amps.is_finite() && *amps > 0.0));

    let impossible = Rest {
        state_high: false,
        ..preset_wins.clone()
    };
    let err = backend
        .resting(cell, SWEEP.corner, &[impossible])
        .unwrap_err();
    assert!(
        matches!(&err, Error::Invalid(detail) if detail.contains("DFFRP") && detail.contains("IQ")),
        "{err}"
    );

    // IQ still agrees with the requested bit, but the actual low QN
    // disagrees with its output function when the declaration says H/H.
    let high_high = BOTH_SKELETON.replace("clear_preset_var2 : L", "clear_preset_var2 : H");
    let lib = Library::from_ast(&parse(&high_high).unwrap()).unwrap();
    let err = backend
        .resting(lib.cell("DFFRP").unwrap(), SWEEP.corner, valid)
        .unwrap_err();
    assert!(
        matches!(&err, Error::Measurement(detail) if detail.contains("DFFRP/QN")),
        "{err}"
    );
}

#[test]
fn mos_flip_flops_capture_at_the_reported_margins() {
    if !common::ngspice::installed("flip-flop characterization") {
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
    common::pulse::compare(&lib, &report, &SWEEP);
    // The engine reads the library and checks a two-flop pipeline with it.
    common::pipeline(&lib, "DFF", true);
    common::pipeline(&lib, "DFFN", false);
}

#[test]
fn mos_flip_flops_recover_and_remove_at_the_reported_margins() {
    if !common::ngspice::installed("flip-flop characterization") {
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
        common::reset_checks(
            &lib,
            flop.cell,
            "CK",
            "D",
            "Q",
            flop.pin,
            flop.rising,
            flop.release,
        );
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
    if !common::ngspice::installed("flip-flop characterization") {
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
    // On this load 100 ps is ample for the data margins, but too short
    // for the clock's high pulse to retain either new bit.
    let high_widths: Vec<_> = report
        .pulse_widths
        .iter()
        .filter(|p| p.edge == Rise)
        .collect();
    assert_eq!(high_widths.len(), sweep.slews_ps.len());
    for point in high_widths {
        assert!(
            point.width_ps > SETTINGS.limits.limit_ps && point.width_ps <= 150.0,
            "{point:?}"
        );
    }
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
    if !common::ngspice::installed("flip-flop characterization") {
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
    if !common::ngspice::installed("flip-flop characterization") {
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
        common::power_deck::check_reset_power(cell, &SWEEP, flop.file, flop.rising);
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
        check_assertion_energy(&lib, flop);
        // The engine reads the library and times a path from the pin through
        // each of its assertion arcs, at each slew of the grid.
        for &slew in SWEEP.slews_ps {
            common::assertion_paths(
                &lib,
                flop.cell,
                "CK",
                "D",
                flop.pin,
                &outputs,
                assertion,
                [slew, slew],
                &[],
            );
        }
    }
}

// DFFRP has both a clear and a preset. Each pin's recovery and removal
// margins are confirmed with the other pin held inactive by three
// hand-written decks at one resolution on either side of the reported
// margin, each delay and transition of each pin's assertion against a
// hand-written deck of its own, and both pins asserted together leave Q
// high and QN low, as the skeleton states. Reproduce with ngspice on
// `PATH`, from the workspace root:
//
// ```sh
// cargo test -p chronos-char --test sequential_ngspice mos_flip_flop_with_clear_and_preset -- --nocapture
// ```
#[test]
fn mos_flip_flop_with_clear_and_preset() {
    if !common::ngspice::installed("flip-flop characterization") {
        return;
    }
    let started = Instant::now();
    let simulator = Ngspice {
        step_ps: 0.2,
        settle_ps: 150.0,
        ..Ngspice::new(BOTH_SOURCE)
    };
    let (text, report) = characterize_with_report(BOTH_SKELETON, &SWEEP, &simulator).unwrap();
    eprintln!(
        "characterized DFFRP in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let cell = lib.cell("DFFRP").unwrap();
    common::power_deck::check_reset_power(cell, &SWEEP, "flops_both.sp", true);
    for pin in ["CK", "D", "RN", "P"] {
        assert!(cell.pin(pin).unwrap().capacitance.is_some_and(|c| c > 0.0));
    }
    let resolution = SETTINGS.limits.resolution_ps;
    let outputs: Vec<&str> = BOTH_PINS[0]
        .outputs
        .iter()
        .map(|(output, _)| *output)
        .collect();
    for flop in &BOTH_PINS {
        check_assertion_energy(&lib, flop);
        let kinds = [TimingType::RecoveryRising, TimingType::RemovalRising];
        for (kind, recovery) in [(kinds[0], true), (kinds[1], false)] {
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
                    if recovery {
                        let settled = stimulus(200.0)
                            .delay_ps
                            .expect("the settled release captures");
                        eprintln!(
                            "{} recovery: {:.3} ps; settled {settled:.3} ps; +res delay {:?} final {:.3}; -res delay {:?} final {:.3}",
                            flop.pin, reported, above.delay_ps, above.final_v, below.delay_ps, below.final_v
                        );
                        assert!(
                            ends_at(&above, q_high),
                            "{}: release at {reported} ps + resolution should capture: {:?}",
                            flop.pin,
                            above
                        );
                        assert!(
                            !ends_at(&below, q_high),
                            "{}: release at {reported} ps - resolution should not capture: {:?}",
                            flop.pin,
                            below
                        );
                    } else {
                        eprintln!(
                            "{} removal: {:.3} ps; +res delay {:?} final {:.3}; -res delay {:?} final {:.3}",
                            flop.pin, reported, above.delay_ps, above.final_v, below.delay_ps, below.final_v
                        );
                        assert!(
                            ends_at(&above, !q_high),
                            "{}: release at {reported} ps + resolution should keep the reset: {:?}",
                            flop.pin,
                            above
                        );
                        assert!(
                            !ends_at(&below, !q_high),
                            "{}: release at {reported} ps - resolution should capture: {:?}",
                            flop.pin,
                            below
                        );
                    }
                }
            }
        }
        let assertion = flop.assertion();
        for &(output, output_edge) in flop.outputs {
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
            let (delay, transition) = if output_edge == Rise {
                (&arc.cell_rise, &arc.rise_transition)
            } else {
                (&arc.cell_fall, &arc.fall_transition)
            };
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
                    assert!((reading.final_v - rail).abs() <= 0.05 * 1.2, "{flop:?}");
                    let (d, t) = (value(delay, slew, load), value(transition, slew, load));
                    eprintln!(
                        "{}/{output} from {} {output_edge:?} slew {slew} load {load}: delay {d:.4} ps, hand-written {delay_ps:.4} ps ({:+.4}); transition {t:.4} ps, hand-written {slew_ps:.4} ps ({:+.4})",
                        flop.cell, flop.pin, delay_ps - d, slew_ps - t
                    );
                    assert!((delay_ps - d).abs() <= ASSERTION_TOLERANCE_PS, "{flop:?}");
                    assert!((slew_ps - t).abs() <= ASSERTION_TOLERANCE_PS, "{flop:?}");
                }
            }
        }
    }
    // Every table point reports its runs, and its margin is the one
    // written: setup and hold over two data edges and, per pin, recovery
    // and removal over its one release edge.
    assert_eq!(
        report.searches.len(),
        8 * SWEEP.slews_ps.len() * SWEEP.slews_ps.len()
    );
    for s in &report.searches {
        let pin = BOTH_PINS.iter().find(|f| f.pin == s.pin);
        let kind = match (s.check, pin) {
            (Check::Setup, _) => TimingType::SetupRising,
            (Check::Hold, _) => TimingType::HoldRising,
            (Check::Recovery, _) => TimingType::RecoveryRising,
            (Check::Removal, _) => TimingType::RemovalRising,
        };
        match s.check {
            Check::Recovery | Check::Removal => {
                assert_eq!(s.edge, pin.unwrap().release, "{s:?}");
            }
            Check::Setup | Check::Hold => assert!(pin.is_none() && s.pin == "D", "{s:?}"),
        }
        let group = check(&lib, &s.cell, &s.pin, kind);
        let table = if s.edge == Rise {
            &group.rise_constraint
        } else {
            &group.fall_constraint
        };
        assert_eq!(s.margin_ps, value(table, s.clock_slew_ps, s.data_slew_ps));
        assert!((3..=24).contains(&s.runs), "{s:?}");
    }
    // Both pins assert on one ramp: the preset dominates, so Q ends high
    // and QN low, which the characterizer's own check reads before any
    // table. The initializing capture stores 0, so Q starts low.
    let output_high = Assertion {
        output: "Q",
        output_edge: Rise,
        data_high: false,
        asserted: Some(("P", true)),
        ..CLEAR_ASSERTION
    };
    let readings = simulator
        .assert(
            cell,
            SWEEP.corner,
            &[
                output_high,
                Assertion {
                    output: "QN",
                    output_edge: Fall,
                    ..output_high
                },
            ],
        )
        .unwrap();
    for (reading, rail) in readings.iter().zip([1.2, 0.0]) {
        eprintln!("both asserted: {reading:?}");
        assert!((reading.final_v - rail).abs() <= 0.05 * 1.2, "{reading:?}");
    }
    // The engine reads the library and times a design with it: both checks
    // on each pin, and a path from each pin through each of its arcs.
    for flop in &BOTH_PINS {
        common::reset_checks(
            &lib,
            flop.cell,
            "CK",
            "D",
            "Q",
            flop.pin,
            true,
            flop.release,
        );
        for &slew in SWEEP.slews_ps {
            common::assertion_paths(
                &lib,
                flop.cell,
                "CK",
                "D",
                flop.pin,
                &outputs,
                flop.assertion(),
                [slew, slew],
                &[],
            );
        }
    }
    // Twenty leakage groups: eight with both pins inactive, four with the
    // clear asserted alone, four with the preset alone and four with both,
    // where IQ is high. Each realizable combination selects exactly one.
    assert_eq!(cell.leakage_power.len(), 20);
    for ck in [false, true] {
        for d in [false, true] {
            for (rn, p) in [(false, false), (false, true), (true, false), (true, true)] {
                for iq in [false, true] {
                    let forced = match (rn, p) {
                        // RN low clears, P high presets, both preset.
                        (false, false) => Some(false),
                        (false, true) | (true, true) => Some(true),
                        (true, false) => None,
                    };
                    let selected: Vec<_> = cell
                        .leakage_power
                        .iter()
                        .filter(|group| {
                            Expr::parse(group.when.as_deref().unwrap()).unwrap().eval(
                                &|name: &str| {
                                    Some(match name {
                                        "CK" => ck,
                                        "D" => d,
                                        "IQ" => iq,
                                        "RN" => rn,
                                        "P" => p,
                                        other => panic!("unexpected variable {other}"),
                                    })
                                },
                            )
                        })
                        .collect();
                    match forced {
                        Some(state) if state != iq => assert!(selected.is_empty()),
                        _ => assert_eq!(selected.len(), 1, "RN={rn} P={p} IQ={iq}"),
                    }
                }
            }
        }
    }
    // A skeleton stating the opposite, that the clear dominates, is refused
    // before any table with the typed error naming both pins.
    let wrong = BOTH_SKELETON
        .replace("clear_preset_var1 : H;", "clear_preset_var1 : L;")
        .replace("clear_preset_var2 : L;", "clear_preset_var2 : H;");
    assert_ne!(wrong, BOTH_SKELETON);
    let err = characterize(&wrong, &SWEEP, &Ngspice::new(BOTH_SOURCE)).unwrap_err();
    eprintln!("clear stated to dominate: {err}");
    assert!(
        matches!(
            &err,
            Error::ResetLevels { cell, clear, preset, output, edge: Fall, reading }
                if cell == "DFFRP" && clear == "RN" && preset == "P" && output == "Q" && *reading > 1.1
        ),
        "{err:?}"
    );
}

#[test]
fn reset_assertion_measures_the_edge_after_reset_feedthrough() {
    if !common::ngspice::installed("flip-flop characterization") {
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
    if !common::ngspice::installed("flip-flop characterization") {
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
    if !common::ngspice::installed("flip-flop characterization") {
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
    fn pulse(
        &self,
        cell: &Cell,
        corner: Corner,
        p: &chronos_char::PulseTrial,
    ) -> Result<[f64; 2], Error> {
        self.backend.pulse(cell, corner, p)
    }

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

    fn toggle(
        &self,
        cell: &Cell,
        corner: Corner,
        toggles: &[Toggle<'_>],
    ) -> Result<Vec<Toggled>, Error> {
        self.backend.toggle(cell, corner, toggles)
    }

    fn assert(
        &self,
        cell: &Cell,
        corner: Corner,
        assertions: &[Assertion<'_>],
    ) -> Result<Vec<Outcome>, Error> {
        self.backend.assert(cell, corner, assertions)
    }

    fn capture(
        &self,
        cell: &Cell,
        corner: Corner,
        captures: &[Capture<'_>],
    ) -> Result<Vec<Outcome>, Error> {
        let outcomes = self.backend.capture(cell, corner, captures)?;
        // Only the power decks load every output.
        for (c, o) in captures
            .iter()
            .zip(&outcomes)
            .filter(|(c, _)| c.load_all_outputs)
        {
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
        let rising_clock = deck.cell == "DFF";
        let (clock_high, bit) = if active {
            (
                rising_clock,
                match deck.deck {
                    Deck::Hold => deck.stored,
                    Deck::Step => !deck.stored,
                    Deck::Trial => panic!("a timing trial"),
                },
            )
        } else {
            (!rising_clock, deck.stored)
        };
        let amperes = self.amperes(&deck.cell, clock_high, bit, bit);
        let index = usize::from(active);
        deck.supply_fc[index] * volts
            - 1000.0 * volts * amperes * deck.rest_ps[index]
            - if rising {
                deck.load_ff * volts * volts
            } else {
                0.0
            }
    }
}

fn energy(table: &Option<PowerTable>, slew: f64, load: f64) -> f64 {
    table.as_ref().expect("a power table").eval(slew, load)
}

/// Independent cycle with the same rail-to-rail slew, loads on every
/// output, and physical rests as the characterized active and return edges.
fn cycle_deck(cell: &str, stored: bool, slew: f64, load_ff: f64, rests: [f64; 2]) -> String {
    let ramp_ps = ramp(slew);
    let spacing = (POWER_SETTLED_PS / 2.0).max(2.0 * ramp_ps);
    let settled = POWER_SETTLED_PS.max(SETTINGS.limits.limit_ps + 2.0 * ramp_ps);
    let init = 10.0 + ramp_ps;
    let returned = init + spacing;
    let active = returned + spacing + settled;
    let back = active + ramp_ps + rests[0];
    let split = back - ramp_ps / 2.0;
    let end = back + ramp_ps / 2.0 + rests[1];
    let start = active - ramp_ps / 2.0;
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
    let (ck0, ck1, instance, extra_load) = if cell == "DFF" {
        (0.0, 1.2, "X ck d q v 0 DFF", String::new())
    } else {
        (
            1.2,
            0.0,
            "X d ck q qn v 0 DFFN",
            format!("Cqn qn 0 {load_ff}f"),
        )
    };
    let step = simulator().step_ps.min(ramp_ps / 100.0);
    format!(
        "\
* hand-written cycle: {cell}, capture from {stored}, {slew} ps, {load_ff} fF
.include models.sp
.include flops.sp
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
Vck ck 0 PWL(0 {ck0} {} {} {} {})
Vd d 0 PWL(0 {d0} {})
{instance}
Cload q 0 {load_ff}f
{extra_load}
.meas tran cycle INTEG i(Vdd) FROM={start}p TO={end}p
.meas tran capture INTEG i(Vdd) FROM={start}p TO={split}p
.tran {step}p {end}p 0 {step}p
.end
",
        edge(init, ck0, ck1),
        edge(returned, ck1, ck0),
        edge(active, ck0, ck1),
        edge(back, ck1, ck0),
        edge(active - settled, d0, d1),
    )
}

/// Run a hand-written deck and return the supply charge over the full
/// cycle and over the capture edge alone, in fC, positive when consumed.
fn cycle_charge(deck: &str) -> [f64; 2] {
    let log = common::ngspice::run(deck);
    ["cycle", "capture"].map(|name| {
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

/// The energy of an `internal_power` group of a pin selected by its
/// condition, `None` for the clock-related group of an output, which states
/// none. The groups an assertion adds there are checked on their own.
fn group<'a>(lib: &'a Library, cell: &str, pin: &str, when: Option<&str>) -> &'a InternalPower {
    let found: Vec<_> = lib
        .cell(cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .internal_power
        .iter()
        .filter(|g| g.when.as_deref() == when)
        .filter(|g| when.is_some() || g.related_pin.as_deref() == Some("CK"))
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
    if !common::ngspice::installed("flip-flop characterization") {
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

    // Every table entry is the rule applied to the recorded decks:
    // each clock edge while holding, and each output's share of the
    // additional cell-wide capture energy.
    for (cell, rising, outputs) in [("DFF", true, &["Q"][..]), ("DFFN", false, &["Q", "QN"][..])] {
        for &slew in SWEEP.slews_ps {
            for &load in SWEEP.loads_ff {
                for stored in [false, true] {
                    let when = if stored { "IQ" } else { "!IQ" };
                    let hold = recorded.deck(cell, "Q", Deck::Hold, stored, slew, load);
                    let active = recorded.energy(&hold, true, false);
                    let ret = recorded.energy(&hold, false, false);
                    let g = group(&lib, cell, "CK", Some(when));
                    assert_eq!(g.related_pin.as_deref(), Some("CK"));
                    let (rise, fall) = if rising { (active, ret) } else { (ret, active) };
                    close(
                        energy(&g.rise_power, slew, load),
                        rise,
                        format!("{cell}/CK {when} rise"),
                    );
                    close(
                        energy(&g.fall_power, slew, load),
                        fall,
                        format!("{cell}/CK {when} fall"),
                    );

                    let capture = recorded.deck(cell, "Q", Deck::Step, stored, slew, load);
                    let cell_energy = recorded.energy(&capture, true, !stored || !rising);
                    let mut sum = active;
                    for &output in outputs {
                        let rises = stored == (output == "QN");
                        let g = group(&lib, cell, output, None);
                        assert_eq!(g.related_pin.as_deref(), Some("CK"));
                        let table = if rises { &g.rise_power } else { &g.fall_power };
                        let share = energy(table, slew, load);
                        close(
                            share,
                            (cell_energy - active) / outputs.len() as f64,
                            format!("{cell}/{output} {when}"),
                        );
                        sum += share;
                    }
                    close(sum, cell_energy, format!("{cell} all outputs {when}"));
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
        let low = recorded.deck(cell, "Q", Deck::Step, from, 8.0, 2.0);
        let high = recorded.deck(cell, "Q", Deck::Step, from, 8.0, 8.0);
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

    // Compare a full cycle to the raw supply integral, for both active
    // clock polarities and all outputs. Restore the two post-ramp leakage
    // corrections and the supply energy of each rising load.
    for (cell, rising, outputs) in [("DFF", true, &["Q"][..]), ("DFFN", false, &["Q", "QN"][..])] {
        for &slew in SWEEP.slews_ps {
            for &load in SWEEP.loads_ff {
                for stored in [false, true] {
                    let after = !stored;
                    let capture = recorded.deck(cell, "Q", Deck::Step, stored, slew, load);
                    let hold = recorded.deck(cell, "Q", Deck::Hold, after, slew, load);
                    let rests = [capture.rest_ps[1], hold.rest_ps[0]];
                    // Independently check the recorded ramp-end to
                    // next-ramp-start/end intervals for the symmetric fixture.
                    let width = ramp(slew);
                    let spacing = (POWER_SETTLED_PS / 2.0).max(2.0 * width);
                    let settled = POWER_SETTLED_PS.max(SETTINGS.limits.limit_ps + 2.0 * width);
                    assert!(
                        (rests[0] - (settled + width / 2.0 + simulator().settle_ps)).abs() < 1e-9
                    );
                    assert!((rests[1] - (spacing + settled - width)).abs() < 1e-9);
                    let [independent, independent_capture] =
                        cycle_charge(&cycle_deck(cell, stored, slew, load, rests))
                            .map(|fc| fc * volts);

                    let when = if stored { "IQ" } else { "!IQ" };
                    let after_when = if after { "IQ" } else { "!IQ" };
                    let clock_energy = |when: &str, rise: bool| {
                        let g = group(&lib, cell, "CK", Some(when));
                        energy(if rise { &g.rise_power } else { &g.fall_power }, slew, load)
                    };
                    let mut active_tables = clock_energy(when, rising);
                    for &output in outputs {
                        let g = group(&lib, cell, output, None);
                        let rises = stored == (output == "QN");
                        active_tables += energy(
                            if rises { &g.rise_power } else { &g.fall_power },
                            slew,
                            load,
                        );
                        if rises {
                            active_tables += load * volts * volts;
                        }
                    }
                    let leak =
                        |clock_high| 1000.0 * volts * amperes[&(cell, clock_high, after, after)];
                    active_tables += leak(rising) * rests[0];
                    assert!((active_tables - independent_capture).abs() <= 0.001 * independent_capture.abs(),
                        "{cell} capture: restored tables {active_tables} vs independent {independent_capture} fJ");
                    let tables = active_tables
                        + clock_energy(after_when, !rising)
                        + leak(!rising) * rests[1];
                    eprintln!(
                        "{cell} cycle capturing {} at {slew} ps and {load} fF: restored tables {tables:.4} fJ, \
                         supply integral {independent:.4} fJ, difference {:+.4} fJ; capture {active_tables:.4} vs {independent_capture:.4} fJ",
                        u8::from(after),
                        tables - independent
                    );
                    assert!(
                        (tables - independent).abs() <= 0.005 * independent.abs(),
                        "{cell} cycle: tables {tables} vs independent {independent} fJ"
                    );
                }
            }
        }
    }

    check_opensta_hold_power(&text, &lib);
}

/// The external `sta` of `OPENSTA_BIN` or `PATH`, when there is one.
fn opensta() -> Option<std::ffi::OsString> {
    let found = std::env::var_os("OPENSTA_BIN")
        .filter(|bin| !bin.is_empty())
        .or_else(|| {
            std::env::var_os("PATH").and_then(|path| {
                std::env::split_paths(&path)
                    .map(|dir| dir.join("sta"))
                    .find(|candidate| candidate.is_file())
                    .map(|path| path.into_os_string())
            })
        });
    if found.is_none() {
        eprintln!("skipping flip-flop report_power: no sta executable; set OPENSTA_BIN");
    }
    found
}

/// Link one instance `u1` of `cell`, its pins `inputs` and `outputs` on
/// ports of their own, against the library `text` in OpenSTA, clock `CK` at
/// 2 ns and 8 ps, and report its sequential internal and switching power in
/// watts under the given activities. Any error or warning fails.
fn opensta_power(
    executable: &std::ffi::OsStr,
    text: &str,
    cell: &str,
    inputs: &[&str],
    outputs: &[&str],
    activity: &str,
) -> (f64, f64) {
    static RUNS: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "chronos-flop-power-{}-{}",
        std::process::id(),
        RUNS.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let liberty = dir.join("flops.lib");
    let verilog = dir.join("top.v");
    let tcl = dir.join("power.tcl");
    std::fs::write(&liberty, text).unwrap();
    let ports: Vec<_> = inputs
        .iter()
        .chain(outputs)
        .map(|p| p.to_lowercase())
        .collect();
    let connections: Vec<_> = inputs
        .iter()
        .chain(outputs)
        .map(|p| format!(".{p}({})", p.to_lowercase()))
        .collect();
    let directions: String = inputs
        .iter()
        .map(|p| format!("input {}; ", p.to_lowercase()))
        .chain(
            outputs
                .iter()
                .map(|p| format!("output {}; ", p.to_lowercase())),
        )
        .collect();
    std::fs::write(
        &verilog,
        format!(
            "module top ({}); {directions}{cell} u1 ({}); endmodule\n",
            ports.join(", "),
            connections.join(", ")
        ),
    )
    .unwrap();
    let loads: String = outputs
        .iter()
        .map(|p| format!("set_load 2 [get_ports {}]\n", p.to_lowercase()))
        .collect();
    let slews: String = inputs
        .iter()
        .filter(|p| **p != "CK")
        .map(|p| format!("set_input_transition 8 [get_ports {}]\n", p.to_lowercase()))
        .collect();
    std::fs::write(&tcl, format!(
        "read_liberty {{{}}}\nread_verilog {{{}}}\nlink_design top\ncreate_clock -period 2000 [get_ports ck]\nset_clock_transition 8 [get_clocks *]\n{slews}{loads}{activity}\nreport_power -digits 8\n",
        liberty.display(), verilog.display()
    )).unwrap();
    let output = Command::new(executable)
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
    let _ = std::fs::remove_dir_all(&dir);
    assert!(output.status.success(), "{report}");
    assert!(
        !report.lines().any(|line| {
            let line = line.to_ascii_lowercase();
            ["error", "warning"].iter().any(|kind| {
                line.trim_start().starts_with(kind) || line.contains(&format!("[{kind}"))
            })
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
        .expect("sequential internal and switching power in watts")
}

/// The mean energy of the rise and the fall of one group at the OpenSTA
/// check's slew and load, in fJ.
fn mean_energy(lib: &Library, cell: &str, pin: &str, when: &str) -> f64 {
    let g = group(lib, cell, pin, Some(when));
    (energy(&g.rise_power, 8.0, 2.0) + energy(&g.fall_power, 8.0, 2.0)) / 2.0
}

/// A consumer that weights the two stored-bit conditions should account
/// for exactly one clock cycle when the output has no switching activity.
fn check_opensta_hold_power(text: &str, lib: &Library) {
    let Some(executable) = opensta() else {
        return;
    };
    let report_power =
        |activity: &str| opensta_power(&executable, text, "DFF", &["CK", "D"], &["Q"], activity);
    let (actual, switching) = report_power(
        "set_case_analysis 0 [get_ports d]\nset_power_activity -pins [get_pins u1/Q] -activity 0 -duty 0",
    );
    let (toggling, _) = report_power(
        "set_power_activity -pins [get_pins u1/D] -activity 1 -duty 0.5\nset_power_activity -pins [get_pins u1/Q] -activity 1 -duty 0.5",
    );
    assert_eq!(switching, 0.0, "a held output has no switching power");

    // OpenSTA may infer the held bit or weight both states. Either way its
    // result must lie between the two measured hold-cycle powers. The clock
    // pin is an input, so its table is evaluated at the first load point.
    let watts = |when| {
        let g = group(lib, "DFF", "CK", Some(when));
        (energy(&g.rise_power, 8.0, 2.0) + energy(&g.fall_power, 8.0, 2.0)) * 1e-15 / 2e-9
    };
    let (low, high) = (watts("!IQ"), watts("IQ"));
    eprintln!("OpenSTA held DFF: {actual:.8e} W; table cycle powers {low:.8e}, {high:.8e} W");
    assert!(
        actual >= low.min(high) * 0.98 && actual <= low.max(high) * 1.02,
        "reported {actual} W, one hold cycle must be between {low} and {high} W"
    );
    // A Q that toggles every cycle adds one output edge per cycle, rise and
    // fall in turn, to the clock's mean over both stored bits, and a D that
    // toggles adds one data edge: the mean of its four groups, each at the
    // probability of its clock level and stored bit.
    let q = group(lib, "DFF", "Q", None);
    let capture = (energy(&q.rise_power, 8.0, 2.0) + energy(&q.fall_power, 8.0, 2.0)) / 2.0;
    let data: f64 = ["!CK&!IQ", "!CK&IQ", "CK&!IQ", "CK&IQ"]
        .iter()
        .map(|when| mean_energy(lib, "DFF", "D", when) / 4.0)
        .sum();
    let expected = (low + high) / 2.0 + (capture + data) * 1e-15 / 2e-9;
    eprintln!("OpenSTA toggling DFF: {toggling:.8e} W; tables {expected:.8e} W");
    assert!(
        (toggling - expected).abs() <= 0.02 * expected,
        "reported {toggling} W for a toggling Q, the tables give {expected} W"
    );
}

/// The first reset flip-flop of the reset fixtures on its own.
const CLEAR_ONLY: &str = r#"
library (clear_only) {
  time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
  current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
  cell (DFFRN) {
    ff (IQ, IQN) { clocked_on : "CK"; next_state : "D"; clear : "RN'"; }
    pin (CK) { direction : input; }
    pin (D) { direction : input; }
    pin (RN) { direction : input; }
    pin (Q) { direction : output; function : "IQ"; }
  }
}"#;

// The restored tables and the raw supply integral of one waveform may differ
// by this fraction of the integral.
const WAVEFORM_TOLERANCE: f64 = 0.005;

/// One `DFFRN` storing low with CK resting low and RN released, then: D
/// rises and falls, RN asserts and releases, D rises, CK captures it and CK
/// returns. Every edge takes `ramp_ps` and is followed by its own rest. The
/// deck integrates the supply from the first of those edges to the end.
fn input_edge_deck(ramp_ps: f64, load_ff: f64, rests: &[f64; 7]) -> (String, f64) {
    // Initialize with a capture of the low data and leave it to settle.
    let mut ck = vec![(0.0, 0.0)];
    for (at, from, to) in [(100.0, 0.0, 1.2), (1100.0, 1.2, 0.0)] {
        ck.extend([(at, from), (at + ramp_ps, to)]);
    }
    // Sources 0 and 1 are D and RN.
    let mut sources = [vec![(0.0, 0.0)], vec![(0.0, 1.2)]];
    let start = 4000.0;
    let mut at = start;
    let edges = [
        (0, 0.0, 1.2),
        (0, 1.2, 0.0),
        (1, 1.2, 0.0),
        (1, 0.0, 1.2),
        (0, 0.0, 1.2),
    ];
    for ((source, from, to), rest) in edges.into_iter().zip(rests) {
        sources[source].extend([(at, from), (at + ramp_ps, to)]);
        at += ramp_ps + rest;
    }
    let [d, rn] = sources;
    for ((from, to), rest) in [(0.0, 1.2), (1.2, 0.0)].into_iter().zip(&rests[5..]) {
        ck.extend([(at, from), (at + ramp_ps, to)]);
        at += ramp_ps + rest;
    }
    let pwl = |points: &[(f64, f64)]| {
        points
            .iter()
            .map(|(at, v)| format!("{at}p {v}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let step = simulator().step_ps.min(ramp_ps / 100.0);
    let deck = format!(
        "\
* hand-written input edges and one capture: {ramp_ps} ps ramps, {load_ff} fF
.include models.sp
.include flops_reset.sp
.temp 25
.options reltol=1e-5
Vdd v 0 1.2
Vck ck 0 PWL({})
Vd d 0 PWL({})
Vrn rn 0 PWL({})
X ck d rn q v 0 DFFRN
Cload q 0 {load_ff}f
.meas tran supply INTEG i(Vdd) FROM={start}p TO={at}p
.meas tran before FIND v(q) AT={start}p
.meas tran after FIND v(q) AT={}p
.tran {step}p {at}p 0 {step}p
.end
",
        pwl(&ck),
        pwl(&d),
        pwl(&rn),
        at - step,
    );
    (deck, at - start)
}

#[test]
fn input_edges_and_a_capture_match_an_independent_supply_integral() {
    if !common::ngspice::installed("flip-flop characterization") {
        return;
    }
    let recorded = PowerRecorded {
        backend: Ngspice {
            source: RESET_SOURCE,
            ..simulator()
        },
        decks: RefCell::default(),
        resting: RefCell::default(),
    };
    let text = characterize_with_report(CLEAR_ONLY, &SWEEP, &recorded)
        .unwrap()
        .0;
    let lib = Library::from_ast(&parse(&text).unwrap()).unwrap();
    let volts = SWEEP.corner.voltage;
    // The leakage of a state of the cell from the library, in watts.
    let watts = |ck: bool, d: bool, rn: bool, iq: bool| {
        let selected: Vec<_> = lib
            .cell("DFFRN")
            .unwrap()
            .leakage_power
            .iter()
            .filter(|g| {
                Expr::parse(g.when.as_deref().unwrap())
                    .unwrap()
                    .eval(&|name: &str| {
                        Some(match name {
                            "CK" => ck,
                            "D" => d,
                            "RN" => rn,
                            "IQ" => iq,
                            other => panic!("unexpected {other}"),
                        })
                    })
            })
            .map(|g| g.value)
            .collect();
        assert_eq!(selected.len(), 1);
        selected[0]
    };
    for &slew in SWEEP.slews_ps {
        for &load in SWEEP.loads_ff {
            let table = |pin: &str, when: Option<&str>, edge: Transition| {
                let g = group(&lib, "DFFRN", pin, when);
                let table = if edge == Rise {
                    &g.rise_power
                } else {
                    &g.fall_power
                };
                energy(table, slew, load)
            };
            let data = |edge| table("D", Some("!CK&RN&!IQ"), edge);
            let clear = |edge| table("RN", Some("!CK&!D&!IQ"), edge);
            let tables = [
                data(Rise),
                data(Fall),
                clear(Fall),
                clear(Rise),
                data(Rise),
                table("CK", Some("RN&!IQ"), Rise) + table("Q", None, Rise),
                table("CK", Some("RN&IQ"), Fall),
            ];
            // The rests of the characterization: a settled margin and the
            // backend's settling time after an input edge, and what the
            // capture and hold decks left after the clock edges.
            let input_rest = POWER_SETTLED_PS + simulator().settle_ps;
            let capture = recorded.deck("DFFRN", "Q", Deck::Step, false, slew, load);
            let hold = recorded.deck("DFFRN", "Q", Deck::Hold, true, slew, load);
            let mut rests = [input_rest; 7];
            rests[5] = capture.rest_ps[1];
            rests[6] = hold.rest_ps[0];
            // CK, D, RN and IQ in the rest after each edge.
            let states = [
                (false, true, true, false),
                (false, false, true, false),
                (false, false, false, false),
                (false, false, true, false),
                (false, true, true, false),
                (true, true, true, true),
                (false, true, true, true),
            ];
            let leakage: f64 = states
                .iter()
                .zip(rests)
                .map(|(&(ck, d, rn, iq), rest)| 1000.0 * watts(ck, d, rn, iq) * rest)
                .sum();
            let restored = tables.iter().sum::<f64>() + leakage + load * volts * volts;

            let (deck, window_ps) = input_edge_deck(ramp(slew), load, &rests);
            let log = common::ngspice::run(&deck);
            let read = |name: &str| {
                log.lines()
                    .find_map(|line| {
                        let (key, value) = line.split_once('=')?;
                        (key.trim() == name).then(|| {
                            let value = value.split_whitespace().next().unwrap();
                            value.parse::<f64>().unwrap()
                        })
                    })
                    .unwrap_or_else(|| panic!("no {name} in {log}"))
            };
            assert!(read("before").abs() < 0.06, "Q starts low");
            assert!((read("after") - volts).abs() < 0.06, "Q captured high");
            // The supply current is negative while the source delivers.
            let integral = -read("supply") * 1e15 * volts;
            eprintln!(
                "DFFRN input edges and capture at {slew} ps and {load} fF over {window_ps} ps: \
                 restored tables {restored:.4} fJ, supply integral {integral:.4} fJ, difference \
                 {:+.4} fJ; D {:.4}/{:.4}, RN {:.4}/{:.4} fJ rise/fall",
                restored - integral,
                data(Rise),
                data(Fall),
                clear(Rise),
                clear(Fall),
            );
            assert!(
                (restored - integral).abs() <= WAVEFORM_TOLERANCE * integral.abs(),
                "tables {restored} vs integral {integral} fJ"
            );
        }
    }
    check_opensta_input_power(&text, &lib);
}

#[test]
fn resting_leakage_requires_the_requested_bit_on_a_delayed_clock() {
    if !common::ngspice::installed("flip-flop characterization") {
        return;
    }
    // A high Q draws an extra 1 uA per volt, so the current independently
    // identifies which bit DFFLATE held during the leakage window. Only
    // its complement is visible to the characterizer.
    let source = format!(
        "{SOURCE}\n\
         .subckt LATE_SENSE ck d qn v g\n\
         Xff ck d q v g DFFLATE\n\
         Gstate v g q g 1u\n\
         Bqn qn g V=V(v,g)-V(q,g)\n\
         .ends LATE_SENSE"
    );
    let skeleton = LATE
        .replace("DFFLATE", "LATE_SENSE")
        .replace("pin (Q)", "pin (QN)")
        .replace("function : \"IQ\"", "function : \"IQN\"");
    let lib = Library::from_ast(&parse(&skeleton).unwrap()).unwrap();
    let cell = lib.cell("LATE_SENSE").unwrap();
    let backend = Ngspice {
        source: &source,
        ..simulator()
    };
    let wrong_polarity = source.replace("V(v,g)-V(q,g)", "V(q,g)");
    let broken = Ngspice {
        source: &wrong_polarity,
        settle_ps: 500.0,
        ..backend
    };
    for state_high in [false, true] {
        let state = Rest {
            clock: "CK",
            clock_edge: Rise,
            data: "D",
            clock_high: true,
            data_high: !state_high,
            state_high,
            clock_ramp_ps: ramp(8.0),
            data_ramp_ps: ramp(8.0),
            resets: Vec::new(),
        };
        let expected = if state_high {
            SWEEP.corner.voltage * 1e-6
        } else {
            0.0
        };
        // At 150 ps the first attempt changes D before the internal clock
        // closes. At 500 ps the first attempt already holds the right bit.
        for settle_ps in [150.0, 500.0] {
            let backend = Ngspice {
                settle_ps,
                ..backend
            };
            let currents = backend
                .resting(cell, SWEEP.corner, std::slice::from_ref(&state))
                .unwrap();
            assert!(
                (currents[0] - expected).abs() < 1e-9,
                "{state:?}: {currents:?}"
            );
        }

        // A reversed output cannot be repaired by waiting. Its supply
        // current is still finite and plausible.
        let err = broken
            .resting(cell, SWEEP.corner, std::slice::from_ref(&state))
            .unwrap_err();
        assert!(
            matches!(&err, Error::Measurement(s) if s.contains("LATE_SENSE/QN")),
            "{err}"
        );
    }
}

#[test]
fn resting_decks_drive_physical_clock_and_reset_levels() {
    if !common::ngspice::installed("flip-flop characterization") {
        return;
    }
    // Independent current probes inside the real reset flip-flops' wrappers
    // distinguish both physical pin levels by orders of magnitude from the
    // cells' gmin leakage.
    let source = format!(
        "{RESET_SOURCE}\n\
        .subckt DFFRN_SENSE ck d rn q v g\n\
        Xff ck d rn q v g DFFRN\n\
        Bprobe v g I=1u*V(ck,g)+2u*V(rn,g)\n\
        .ends DFFRN_SENSE\n\
        .subckt DFFNP_SENSE d ck p q qn v g\n\
        Xff d ck p q qn v g DFFNP\n\
        Bprobe v g I=1u*V(ck,g)+2u*V(p,g)\n\
        .ends DFFNP_SENSE"
    );
    let skeleton = RESET_SKELETON
        .replace("DFFRN", "DFFRN_SENSE")
        .replace("DFFNP", "DFFNP_SENSE");
    let lib = Library::from_ast(&parse(&skeleton).unwrap()).unwrap();
    let backend = Ngspice {
        source: &source,
        ..simulator()
    };
    for flop in &RESET_FLOPS {
        let cell = lib.cell(&format!("{}_SENSE", flop.cell)).unwrap();
        let mut states = Vec::new();
        for ck in [false, true] {
            for reset_high in [false, true] {
                states.push(Rest {
                    clock: "CK",
                    clock_edge: if flop.rising { Rise } else { Fall },
                    data: "D",
                    clock_high: ck,
                    data_high: flop.reset_q_high,
                    state_high: flop.reset_q_high,
                    clock_ramp_ps: 10.0,
                    data_ramp_ps: 10.0,
                    resets: vec![(flop.pin, reset_high)],
                });
            }
        }
        let mut currents = backend.resting(cell, SWEEP.corner, &states).unwrap();
        // Ramps as long as the settling time, and longer: the deck still
        // leaves the settling time between one ramp and the next.
        for (settle_ps, ramp_ps) in [(10.0, 10.0), (10.0, 40.0), (500.0, 500.0), (500.0, 600.0)] {
            let slow: Vec<_> = states
                .iter()
                .map(|state| Rest {
                    clock_ramp_ps: ramp_ps,
                    data_ramp_ps: ramp_ps,
                    // The data ramps too, where that cannot fight an
                    // asserted reset.
                    data_high: state.data_high != (state.resets[0].1 != (flop.asserted > 0.0)),
                    ..state.clone()
                })
                .collect();
            let backend = Ngspice {
                settle_ps,
                ..backend
            };
            currents.extend(backend.resting(cell, SWEEP.corner, &slow).unwrap());
        }
        for (state, measured) in states.iter().cycle().zip(currents) {
            let expected = SWEEP.corner.voltage
                * (1e-6 * f64::from(u8::from(state.clock_high))
                    + 2e-6 * f64::from(u8::from(state.resets[0].1)));
            assert!(
                (measured - expected).abs() < 1e-9,
                "{} {state:?}: {measured} A vs {expected} A",
                flop.cell
            );
        }
    }
}

#[test]
fn asymmetric_clock_ramps_measure_their_own_supply_windows() {
    if !common::ngspice::installed("flip-flop characterization") {
        return;
    }
    // A clock-dependent supply current is zero on both rails and integrates
    // to 1 mA * ramp / 6 on a linear ramp, regardless of the edge polarity.
    // This makes the waveform duration and supply-window endpoints directly
    // observable without depending on a transistor cell's switching energy.
    let lib = Library::from_ast(&parse(SKELETON).unwrap()).unwrap();
    let source = "\
.subckt DFF ck d q v g
Bprobe v g I=1m*V(ck,g)*(1.2-V(ck,g))/1.44
Eq q g ck g 1
.ends DFF";
    let backend = Ngspice {
        source,
        settle_ps: 10.0,
        ..simulator()
    };
    let cell = lib.cell("DFF").unwrap();
    for edge in [Rise, Fall] {
        let capture = Capture {
            clock: "CK",
            data: "D",
            output: "Q",
            clock_edge: edge,
            output_edge: edge,
            clock_at_ps: [20.0, 100.0, 200.0],
            data_high: false,
            data_at_ps: None,
            horizon_ps: 260.0,
            clock_ramp_ps: 10.0,
            clock_return_ramp_ps: 20.0,
            data_ramp_ps: 10.0,
            load_ff: 0.0,
            load_all_outputs: true,
            rise_v: 0.9,
            fall_v: 0.6,
            output_v: 0.6,
            slew_from_v: if edge == Rise { 0.12 } else { 1.08 },
            slew_to_v: if edge == Rise { 1.08 } else { 0.12 },
            reset: None,
        };
        let outcome = backend.capture(cell, SWEEP.corner, &[capture]).unwrap()[0];
        let expected_rest = if edge == Rise {
            [82.5, 67.5]
        } else {
            [90.0, 65.0]
        };
        assert_eq!(outcome.rest_ps, expected_rest);
        for (charge, expected) in outcome.supply_fc.iter().zip([20.0 / 6.0, 10.0 / 6.0]) {
            assert!(
                (charge - expected).abs() < 0.001 * expected,
                "{edge}: {charge} fC vs {expected} fC"
            );
        }
    }
}

/// OpenSTA reads the data and clear groups of `DFFRN` and counts each as
/// its transition density times the sum over the groups of the probability
/// of the `when` times the mean of the rise and fall energies.
fn check_opensta_input_power(text: &str, lib: &Library) {
    let Some(executable) = opensta() else {
        return;
    };
    let power = |d: [f64; 2], rn: [f64; 2]| {
        let activity = format!(
            "set_power_activity -pins [get_pins u1/D] -activity {} -duty {}\n\
             set_power_activity -pins [get_pins u1/RN] -activity {} -duty {}\n\
             set_power_activity -pins [get_pins u1/Q] -activity 0 -duty 0",
            d[0], d[1], rn[0], rn[1]
        );
        opensta_power(
            &executable,
            text,
            "DFFRN",
            &["CK", "D", "RN"],
            &["Q"],
            &activity,
        )
        .0
    };
    let watts = |fj: f64| fj * 1e-15 / 2e-9;
    let close = |found: f64, expected: f64, what: &str| {
        eprintln!("OpenSTA DFFRN {what} edges: {found:.8e} W; tables {expected:.8e} W");
        assert!(
            (found - expected).abs() <= 0.02 * expected.abs(),
            "{what}: {found} vs {expected} W"
        );
    };
    // One D transition per clock with RN released. The clock is high half
    // the time and OpenSTA gives the stored bit the data's probability,
    // here one half: each released D group has a quarter.
    let data: f64 = ["!CK&RN&!IQ", "!CK&RN&IQ", "CK&RN&!IQ", "CK&RN&IQ"]
        .iter()
        .map(|when| mean_energy(lib, "DFFRN", "D", when) / 4.0)
        .sum();
    close(
        power([1.0, 0.5], [0.0, 1.0]) - power([0.0, 0.5], [0.0, 1.0]),
        watts(data),
        "data",
    );
    // Keep RN's duty fixed in both runs so the clock spends the same
    // fraction of time under reset. The difference is RN's edge energy.
    // D low holds the stored bit low; the two groups share the clock's time.
    let clear: f64 = ["!CK&!D&!IQ", "CK&!D&!IQ"]
        .iter()
        .map(|when| mean_energy(lib, "DFFRN", "RN", when) / 2.0)
        .sum();
    close(
        power([0.0, 0.0], [1.0, 0.5]) - power([0.0, 0.0], [0.0, 0.5]),
        watts(clear),
        "clear",
    );
}

#[test]
fn an_input_edge_that_moves_an_output_is_a_measurement_error() {
    if !common::ngspice::installed("flip-flop characterization") {
        return;
    }
    let lib = Library::from_ast(&parse(RESET_SKELETON).unwrap()).unwrap();
    let cell = lib.cell("DFFRN").unwrap();
    // Asserting the clear while the cell stores high switches Q.
    let toggle = Toggle {
        outputs_after: None,
        from: Rest {
            clock: "CK",
            clock_edge: Rise,
            data: "D",
            clock_high: false,
            data_high: true,
            state_high: true,
            clock_ramp_ps: 10.0,
            data_ramp_ps: 10.0,
            resets: vec![("RN", true)],
        },
        pin: "RN",
        ramps_ps: [10.0; 2],
        settle_ps: POWER_SETTLED_PS,
        load_ff: 2.0,
    };
    let err = Ngspice {
        source: RESET_SOURCE,
        ..simulator()
    }
    .toggle(cell, SWEEP.corner, &[toggle])
    .unwrap_err();
    assert!(
        matches!(&err, Error::Measurement(m) if m.contains("did not hold")),
        "{err:?}"
    );
}
