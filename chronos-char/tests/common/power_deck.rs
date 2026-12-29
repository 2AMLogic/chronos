//! Independent supply-energy decks for the 1.2 V MOS latch and flip-flop fixtures.
#![allow(dead_code)]

use chronos::liberty::{Cell, Direction};
use chronos_char::Sweep;
use std::collections::BTreeMap;

// The rest after the measured edge of a hand-written input deck, in ps, and
// the tail of it over which the deck averages the current of the new state.
const INPUT_REST: f64 = 1000.0;
const INPUT_TAIL: f64 = 300.0;

/// The energy in fJ of one edge of a sequential input from the state
/// `levels` (every other input and the stored bit), on a hand-written deck
/// of its own timeline. With the data at the stored bit, the enable opens at
/// 100 ps, closes at 300 ps and, for a state with the latch open, opens
/// again at 500 ps; the data takes its level at 700 ps; the measured ramp
/// starts at 1500 ps. An asynchronous pin that is not switching holds its
/// level throughout. The energy is the supply integral from the start of
/// the ramp less the current at the end of the run over the rest after the
/// ramp. A switching event also deducts the load of each rising output.
#[allow(clippy::too_many_arguments)]
pub fn input_edge_energy(
    file: &str,
    cell: &str,
    opens_high: bool,
    pin: &str,
    rises: bool,
    levels: &BTreeMap<String, bool>,
    slew: f64,
    load: f64,
    q_after_switch: Option<bool>,
) -> f64 {
    let volts = 1.2;
    let ramp_ps = slew / 0.8;
    let v = |high: bool| if high { volts } else { 0.0 };
    let (before, after) = (v(!rises), v(rises));
    let (closed, open) = (v(!opens_high), v(opens_high));
    let state = v(levels["IQ"]);
    let (at, end) = (1500.0, 1500.0 + ramp_ps + INPUT_REST);
    let point = |at: f64, from: f64, to: f64| format!("{at}p {from} {}p {to}", at + ramp_ps);
    let measured = point(at, before, after);
    // The enable's level in the state, or before its measured edge.
    let clock = if cell.starts_with("DFF") { "CK" } else { "E" };
    let enable_level = if pin == clock { !rises } else { levels[clock] };
    let mut enable = vec![
        format!("0 {closed}"),
        point(100.0, closed, open),
        point(300.0, open, closed),
    ];
    if v(enable_level) == open {
        enable.push(point(500.0, closed, open));
    }
    if pin == clock {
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
        "DFFRN" => ("e d rn q", &["q"]),
        "DFFNP" => ("d e p q qn", &["q", "qn"]),
        "DFFRP" => ("e d rn p q qn", &["q", "qn"]),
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
    for node in outputs {
        measures.push(format!(".meas tran before{node} FIND v({node}) AT={at}p"));
        measures.push(format!(
            ".meas tran after{node} FIND v({node}) AT={}p",
            end - 1.0
        ));
    }
    let step = (ramp_ps / 100.0).max(0.2).min(ramp_ps / 40.0);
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
    let log = super::ngspice::run(&text);
    let read = |name: &str| {
        log.lines()
            .find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == name)
                    .then(|| value.split_whitespace().next()?.parse::<f64>().ok())?
            })
            .unwrap_or_else(|| panic!("no {name} in {log}"))
    };
    let mut rising = 0;
    for node in outputs {
        let initial = levels["IQ"] != (*node == "qn");
        let final_high = q_after_switch.map_or(initial, |q| q != (*node == "qn"));
        let before = read(&format!("before{node}"));
        let after = read(&format!("after{node}"));
        assert!(
            (before - v(initial)).abs() < 0.05 * volts
                && (after - v(final_high)).abs() < 0.05 * volts,
            "{cell} {pin} rises={rises} {levels:?}: {node} went from {before} to {after} V"
        );
        rising += usize::from(!initial && final_high);
        if initial == final_high {
            let (min, max) = (read(&format!("min{node}")), read(&format!("max{node}")));
            assert!(
                max < volts / 2.0 || min > volts / 2.0,
                "{cell} {pin} rises={rises} {levels:?}: {node} moved, {min}..{max} V"
            );
        }
    }
    -(read("supply") - read("rest") * INPUT_REST * 1e-12) * volts * 1e15
        - rising as f64 * load * volts * volts
}

/// The levels a `when` condition states, by name.
pub fn stated(when: &str) -> BTreeMap<String, bool> {
    when.split('&')
        .map(|term| {
            (
                term.trim_start_matches('!').to_owned(),
                !term.starts_with('!'),
            )
        })
        .collect()
}

/// Every new table entry against an isolated input ramp. The MOS fixtures
/// have complementary outputs, including their both-asserted state.
pub fn check_reset_power(cell: &Cell, sweep: &Sweep<'_>, file: &str, active_high: bool) {
    let flip_flop = cell.ff.is_some();
    let mut entries = 0;
    let mut worst = 0.0_f64;
    let output_count = cell
        .pins
        .iter()
        .filter(|p| p.direction == Direction::Output)
        .count();
    for pin in &cell.pins {
        for group in &pin.internal_power {
            let Some(when) = &group.when else { continue };
            let related = group.related_pin.as_deref().unwrap();
            let output = pin.direction == Direction::Output;
            let mut levels = stated(when);
            if !output && !(flip_flop && pin.name == "CK" && levels.contains_key("D")) {
                continue;
            }
            if output {
                assert!(matches!(related, "RN" | "P"));
            }
            for (rises, table) in [(true, &group.rise_power), (false, &group.fall_power)] {
                let Some(table) = table else { continue };
                // P forces Q high and RN forces Q low. Both are dominant on
                // their switching cases, so a rising input always raises Q
                // (P asserting or active-low RN releasing).
                let q_after = output.then_some(rises != (pin.name == "QN"));
                if let Some(q) = q_after {
                    levels.insert("IQ".into(), !q);
                }
                for &slew in sweep.slews_ps {
                    for &load in sweep.loads_ff {
                        let event = input_edge_energy(
                            file,
                            &cell.name,
                            active_high,
                            related,
                            q_after.unwrap_or(rises),
                            &levels,
                            slew,
                            load,
                            q_after,
                        );
                        let expected = if output {
                            event / output_count as f64
                        } else {
                            event
                        };
                        let found = table.eval(slew, load);
                        let difference = (found - expected).abs();
                        entries += 1;
                        worst = worst.max(difference);
                        assert!(difference < 0.1,
                            "{}/{} from {related} `{when}` rises={rises} {slew} ps/{load} fF: table {found:.5}, independent {expected:.5} fJ", cell.name, pin.name);
                    }
                }
            }
        }
    }
    assert!(
        entries > 0,
        "{}: missing conditional reset tables",
        cell.name
    );
    eprintln!(
        "{}: checked {entries} conditional reset energy entries, largest difference {worst:.5} fJ",
        cell.name
    );
}
