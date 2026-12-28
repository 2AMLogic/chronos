//! Characterize three SKY130 HD cells and report each value beside the
//! published one. `scripts/sky130-char-probe.sh` fetches and verifies the
//! inputs and runs this; `chronos-char/probes/sky130/README.md` states what
//! is and is not matched. Writes `<cell>.lib` and `report.md`.

use chronos::liberty::{parse, Group, Item};
use chronos_char::{characterize, Corner, Limits, Ngspice, SetupHold, Sweep};
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt::Write;
use std::path::Path;
use std::{env, fs, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// Models of the two devices the cells use, in inclusion order. The corner
/// files include the `.pm3` files beside them.
const MODELS: [&str; 4] = [
    "nfet_01v8__mismatch.corner",
    "nfet_01v8__tt.corner",
    "pfet_01v8_hvt__mismatch.corner",
    "pfet_01v8_hvt__tt.corner",
];

/// One cell: its skeleton pins, the subcircuit that puts the upstream
/// terminals in skeleton order followed by supply and ground, and its axes.
struct Case {
    name: &'static str,
    upstream: &'static str,
    wrapper: &'static str,
    body: &'static str,
    slews_ps: [f64; 2],
    loads_ff: [f64; 2],
}

// The loads are coordinates of the published delay tables of each cell. The
// combinational slews are too. The flip-flop's slews are coordinates of its
// constraint tables, so 500 ps is interpolated in its delay tables.
const CASES: [Case; 3] = [
    Case {
        name: "inv_1",
        upstream: "sky130_fd_sc_hd__inv_1",
        wrapper: ".subckt inv_1 A Y VPWR VGND\n\
                  X0 A VGND VGND VPWR VPWR Y sky130_fd_sc_hd__inv_1\n.ends\n",
        body: "pin (A) { direction : input; }
               pin (Y) { direction : output; function : \"!A\"; }",
        slews_ps: [23.0506, 122.474],
        loads_ff: [3.56533, 25.4232],
    },
    Case {
        name: "nand2_1",
        upstream: "sky130_fd_sc_hd__nand2_1",
        wrapper: ".subckt nand2_1 A B Y VPWR VGND\n\
                  X0 A B VGND VGND VPWR VPWR Y sky130_fd_sc_hd__nand2_1\n.ends\n",
        body: "pin (A) { direction : input; }
               pin (B) { direction : input; }
               pin (Y) { direction : output; function : \"!(A B)\"; }",
        slews_ps: [23.0506, 122.474],
        loads_ff: [3.46659, 24.0345],
    },
    Case {
        name: "dfxtp_1",
        upstream: "sky130_fd_sc_hd__dfxtp_1",
        wrapper: ".subckt dfxtp_1 CLK D Q VPWR VGND\n\
                  X0 CLK D VGND VGND VPWR VPWR Q sky130_fd_sc_hd__dfxtp_1\n.ends\n",
        body: "ff (IQ, IQN) { clocked_on : \"CLK\"; next_state : \"D\"; }
               pin (CLK) { direction : input; }
               pin (D) { direction : input; }
               pin (Q) { direction : output; function : \"IQ\"; }",
        slews_ps: [10.0, 500.0],
        loads_ff: [3.43455, 23.5923],
    },
];

/// The maximum transient step. ngspice decks use the smaller of this and a
/// hundredth of the input ramp.
const STEP_PS: f64 = 1.0;

fn skeleton(case: &Case) -> String {
    let mut thresholds = String::new();
    for edge in ["rise", "fall"] {
        for (name, value) in [
            ("input_threshold_pct", 50),
            ("output_threshold_pct", 50),
            ("slew_lower_threshold_pct", 20),
            ("slew_upper_threshold_pct", 80),
        ] {
            writeln!(thresholds, "{name}_{edge} : {value};").unwrap();
        }
    }
    format!(
        "library (sky130_probe) {{
           time_unit : \"1ps\"; capacitive_load_unit (1, ff); voltage_unit : \"1V\";
           current_unit : \"1mA\"; pulling_resistance_unit : \"1kohm\";
           leakage_power_unit : \"1nW\"; slew_derate_from_library : 1;
           {thresholds}
           cell ({}) {{ {} }}
         }}",
        case.name, case.body
    )
}

// --- Reading Liberty groups ---------------------------------------------

fn groups<'a: 'b, 'b>(
    items: &'b [Item<'a>],
    name: &'b str,
) -> impl Iterator<Item = &'b Group<'a>> + 'b {
    items.iter().filter_map(move |item| match item {
        Item::Group(g) if g.name == name => Some(g),
        _ => None,
    })
}

fn arg<'a>(group: &Group<'a>) -> &'a str {
    group.args.first().map_or("", |v| v.unquoted())
}

fn attr<'a>(group: &Group<'a>, name: &str) -> Option<&'a str> {
    group.items.iter().find_map(|item| match item {
        Item::Attr(a) if a.name == name => Some(a.value.unquoted()),
        _ => None,
    })
}

fn number(group: &Group, name: &str) -> Result<f64> {
    Ok(attr(group, name)
        .ok_or_else(|| format!("no {name} in {}", arg(group)))?
        .parse()?)
}

fn numbers(group: &Group, name: &str) -> Result<Vec<f64>> {
    let values = group
        .items
        .iter()
        .find_map(|item| match item {
            Item::ComplexAttr(a) if a.name == name => Some(&a.values),
            _ => None,
        })
        .ok_or_else(|| format!("no {name} in {}", group.name))?;
    let mut out = Vec::new();
    for value in values {
        for text in value.unquoted().split(',') {
            out.push(text.trim().parse()?);
        }
    }
    Ok(out)
}

fn pin<'a, 'b>(cell: &'b Group<'a>, name: &str) -> Result<&'b Group<'a>> {
    Ok(groups(&cell.items, "pin")
        .find(|g| arg(g) == name)
        .ok_or_else(|| format!("no pin {name}"))?)
}

/// The table `table` of the timing group of `pin` with the given related pin
/// and timing type. A missing `timing_type` means combinational.
fn table<'a, 'b>(
    cell: &'b Group<'a>,
    name: &str,
    related: &str,
    kind: &str,
    table: &str,
) -> Result<&'b Group<'a>> {
    let timing = pin(cell, name)?;
    let found = groups(&timing.items, "timing")
        .filter(|g| attr(g, "related_pin") == Some(related))
        .filter(|g| attr(g, "timing_type").unwrap_or("combinational") == kind)
        .find_map(|g| {
            g.items.iter().find_map(|item| match item {
                Item::Group(t) if t.name == table => Some(t),
                _ => None,
            })
        });
    Ok(found.ok_or_else(|| format!("no {kind} {table} on {name} from {related}"))?)
}

/// The segment of `axis` that holds `x`, the fraction of the way along it,
/// and whether `x` is one of the axis points. Refuses to extrapolate.
fn locate(axis: &[f64], x: f64) -> Result<(usize, f64, bool)> {
    let close = |a: f64| (a - x).abs() <= 1e-4 * x.abs();
    let exact = axis.iter().any(|&a| close(a));
    let i = axis
        .windows(2)
        .position(|w| (x >= w[0] || close(w[0])) && (x <= w[1] || close(w[1])))
        .ok_or_else(|| format!("{x} is outside the published axis {axis:?}"))?;
    Ok((i, (x - axis[i]) / (axis[i + 1] - axis[i]), exact))
}

/// Bilinear interpolation of a published table at `(first, second)`, in the
/// units of its axes.
fn lookup(table: &Group, first: f64, second: f64) -> Result<(f64, bool)> {
    let (x, y) = (numbers(table, "index_1")?, numbers(table, "index_2")?);
    let values = numbers(table, "values")?;
    let (i, u, exact_x) = locate(&x, first)?;
    let (j, v, exact_y) = locate(&y, second)?;
    let at = |i: usize, j: usize| values[i * y.len() + j];
    let low = at(i, j) * (1.0 - v) + at(i, j + 1) * v;
    let high = at(i + 1, j) * (1.0 - v) + at(i + 1, j + 1) * v;
    Ok((low * (1.0 - u) + high * u, exact_x && exact_y))
}

/// The literals of a `when` condition, with the stored bit named as the
/// published library names it.
fn literals(when: &str) -> BTreeSet<String> {
    when.split('&')
        .map(|term| term.trim().replace("IQ", "Q"))
        .collect()
}

fn leakage(cell: &Group) -> Result<Vec<(String, BTreeSet<String>, f64)>> {
    groups(&cell.items, "leakage_power")
        .map(|g| {
            let when = attr(g, "when").ok_or("leakage_power without when")?;
            Ok((when.to_owned(), literals(when), number(g, "value")?))
        })
        .collect()
}

// --- Comparison ---------------------------------------------------------

#[derive(Default)]
struct Report {
    timing: String,
    capacitance: String,
    leakage: String,
    constraints: String,
}

fn compare(case: &Case, ours: &str, published: &Group, report: &mut Report) -> Result<()> {
    let ast = parse(ours)?;
    let library = groups(&ast.items, "library").next().ok_or("no library")?;
    let cell = groups(&library.items, "cell")
        .find(|g| arg(g) == case.name)
        .ok_or("no characterized cell")?;
    let name = case.name;
    let (slews, loads) = (case.slews_ps, case.loads_ff);
    let ours_at = |group: &Group, i: usize, j: usize| -> Result<f64> {
        Ok(numbers(group, "values")?[i * 2 + j])
    };

    let (output, inputs, related, kind): (_, &[&str], &[&str], _) = match name {
        "inv_1" => ("Y", &["A"], &["A"], "combinational"),
        "nand2_1" => ("Y", &["A", "B"], &["A", "B"], "combinational"),
        _ => ("Q", &["CLK", "D"], &["CLK"], "rising_edge"),
    };
    for from in related {
        for (what, key) in [
            ("delay, output rise", "cell_rise"),
            ("delay, output fall", "cell_fall"),
            ("slew, output rise", "rise_transition"),
            ("slew, output fall", "fall_transition"),
        ] {
            let measured = table(cell, output, from, kind, key)?;
            let reference = table(published, output, from, kind, key)?;
            for (i, slew) in slews.into_iter().enumerate() {
                for (j, load) in loads.into_iter().enumerate() {
                    let value = ours_at(measured, i, j)?;
                    // Published axes and values are in ns and pF.
                    let (expected, exact) = lookup(reference, slew / 1000.0, load / 1000.0)?;
                    let expected = expected * 1000.0;
                    writeln!(
                        report.timing,
                        "| {name} | {from}→{output} | {what} | {slew} | {load} | {} | {value:.2} | {expected:.2} | {:+.2} |",
                        if exact { "exact" } else { "interp." },
                        value - expected
                    )?;
                }
            }
        }
    }

    for input in inputs {
        let value = number(pin(cell, input)?, "capacitance")?;
        let reference = pin(published, input)?;
        let [mean, rise, fall] = ["capacitance", "rise_capacitance", "fall_capacitance"]
            .map(|key| number(reference, key).map(|pf| pf * 1000.0));
        let mean = mean?;
        writeln!(
            report.capacitance,
            "| {name} | {input} | {value:.3} | {mean:.3} | {:+.3} | {:.3} | {:.3} |",
            value - mean,
            rise?,
            fall?
        )?;
    }

    let measured = leakage(cell)?;
    let reference = leakage(published)?;
    if measured.len() != reference.len() {
        return Err(format!("{name}: leakage state counts differ").into());
    }
    let (mut sum, mut published_sum) = (0.0, 0.0);
    for (when, state, expected) in &reference {
        let value = measured
            .iter()
            .find(|(_, s, _)| s == state)
            .ok_or_else(|| format!("{name}: no leakage for {when}"))?
            .2;
        sum += value;
        published_sum += expected;
        // nW in both libraries, reported in pW.
        writeln!(
            report.leakage,
            "| {name} | `{when}` | {:.3} | {:.3} | {:+.3} |",
            value * 1000.0,
            expected * 1000.0,
            (value - expected) * 1000.0
        )?;
    }
    let states = reference.len() as f64;
    let (mean, expected) = (sum / states, published_sum / states);
    writeln!(
        report.leakage,
        "| {name} | mean of {states} states | {:.3} | {:.3} | {:+.3} |",
        mean * 1000.0,
        expected * 1000.0,
        (mean - expected) * 1000.0
    )?;

    if name == "dfxtp_1" {
        for (check, kind) in [("setup", "setup_rising"), ("hold", "hold_rising")] {
            for (edge, key) in [("rise", "rise_constraint"), ("fall", "fall_constraint")] {
                let measured = table(cell, "D", "CLK", kind, key)?;
                let reference = table(published, "D", "CLK", kind, key)?;
                for (i, clock) in slews.into_iter().enumerate() {
                    for (j, data) in slews.into_iter().enumerate() {
                        let value = ours_at(measured, i, j)?;
                        // index_1 is the clock slew, index_2 the data slew.
                        let (expected, exact) = lookup(reference, clock / 1000.0, data / 1000.0)?;
                        let expected = expected * 1000.0;
                        writeln!(
                            report.constraints,
                            "| {check} | D {edge} | {clock} | {data} | {} | {value:.2} | {expected:.2} | {:+.2} |",
                            if exact { "exact" } else { "interp." },
                            value - expected
                        )?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn include(path: &Path) -> Result<String> {
    let text = path.to_str().ok_or("non-UTF-8 path")?;
    if text.contains(['"', '\n', '\r']) {
        return Err(format!("invalid SPICE include path {text:?}").into());
    }
    Ok(format!(".include \"{text}\"\n"))
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [pdk, liberty, out, only @ ..] = &args[..] else {
        return Err("expected PDK_DIR PUBLISHED.lib OUT_DIR [CELL ...]".into());
    };
    let pdk = fs::canonicalize(pdk)?;
    let out = Path::new(out);
    fs::create_dir_all(out)?;
    let published = fs::read_to_string(liberty)?;
    let published = parse(&published)?;
    let published = groups(&published.items, "library")
        .next()
        .ok_or("no library")?;

    let mut report = Report::default();
    for case in CASES
        .iter()
        .filter(|case| only.is_empty() || only.iter().any(|c| c == case.name))
    {
        // The models give device dimensions in micrometres.
        // ngspice's default `gmin` of 1e-12 S passes picowatts at 1.8 V,
        // more than the published leakage of several states.
        let mut source = String::from(".option scale=1.0u\n.option gmin=1e-15\n");
        for model in MODELS {
            source += &include(&pdk.join(format!("sky130_fd_pr__{model}.spice")))?;
        }
        source += &include(&pdk.join(format!("{}.spice", case.upstream)))?;
        source += case.wrapper;

        let sweep = Sweep {
            corner: Corner {
                voltage: 1.8,
                temperature: 25.0,
            },
            slews_ps: &case.slews_ps,
            loads_ff: &case.loads_ff,
            setup_hold: SetupHold {
                limits: Limits {
                    bracket_ps: [0.0, 32.0],
                    limit_ps: 1000.0,
                    resolution_ps: 0.5,
                },
                // The published `violation_delay_degrade_pct`.
                degradation: 0.10,
                settled_ps: 2000.0,
            },
        };
        let mut simulator = Ngspice::new(&source);
        simulator.step_ps = STEP_PS;
        let start = Instant::now();
        let text = characterize(&skeleton(case), &sweep, &simulator)?;
        eprintln!(
            "{}: characterized in {:.0} s",
            case.name,
            start.elapsed().as_secs_f64()
        );
        fs::write(out.join(format!("{}.lib", case.name)), &text)?;
        let cell = groups(&published.items, "cell")
            .find(|g| arg(g) == case.upstream)
            .ok_or_else(|| format!("no published cell {}", case.upstream))?;
        compare(case, &text, cell, &mut report)?;
    }

    let text = format!(
        "Difference is measured minus published. Times are in ps, capacitance in fF, \
leakage in pW.\n\n\
## Delay and output slew\n\n\
| cell | arc | quantity | input slew | load | reference point | measured | published | difference |\n\
|---|---|---|---:|---:|---|---:|---:|---:|\n{}\n\
## Input capacitance\n\n\
| cell | pin | measured | published `capacitance` | difference | published rise | published fall |\n\
|---|---|---:|---:|---:|---:|---:|\n{}\n\
## Leakage\n\n\
| cell | state | measured | published | difference |\n\
|---|---|---:|---:|---:|\n{}\n\
## Setup and hold of dfxtp_1 against CLK rise\n\n\
| check | data edge | clock slew | data slew | reference point | measured | published | difference |\n\
|---|---|---:|---:|---|---:|---:|---:|\n{}",
        report.timing, report.capacitance, report.leakage, report.constraints
    );
    fs::write(out.join("report.md"), text)?;
    Ok(())
}
