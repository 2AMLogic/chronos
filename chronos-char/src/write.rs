//! Liberty Reference Manual R-2020.09, library, lu_table_template,
//! power_lut_template, cell, ff, latch, leakage_power, pin, timing and
//! internal_power groups. Only the scalar combinational, flip-flop and
//! latch subsets we measure. A `leakage_power` or `internal_power` group
//! states a `when` condition when it holds for one state of the cell.

use super::{groups, Constraint, Leakage, Power, Sweep, Thresholds, Timing};
use chronos::liberty::{Cell, Direction, Group, Item, TimingSense};
use chronos::sta::Transition::{Fall, Rise};
use std::collections::BTreeMap;
use std::fmt::Write;

// Seventeen significant digits round-trip finite f64 values, including
// adjacent axis points and small charges.
fn numbers(values: impl Iterator<Item = f64>) -> String {
    values
        .map(|x| format!("{x:.16e}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A `values` row: each row of the grid on its own line.
fn rows(values: &[f64], columns: usize) -> String {
    values
        .chunks_exact(columns)
        .map(|row| format!("\"{}\"", numbers(row.iter().copied())))
        .collect::<Vec<_>>()
        .join(", \\\n                  ")
}

/// Everything measured for one cell, by pin.
pub(super) struct Tables<'a> {
    /// The input capacitance of each input pin and the released capacitance
    /// of a three-state output, in fF.
    pub caps: BTreeMap<&'a str, f64>,
    /// The delay and slew arcs, each on the output it sits on.
    pub timings: Vec<Timing<'a>>,
    /// The constraint checks, each on the pin it sits on.
    pub constraints: Vec<Constraint<'a>>,
    /// The leakage over the input states of a combinational cell, or the
    /// resting states of a sequential one.
    pub leakage: Option<Leakage>,
    /// The internal energy of each arc, on the pin it sits on.
    pub powers: Vec<Power<'a>>,
}

pub(super) fn header(name: &str, sweep: &Sweep, t: &Thresholds) -> String {
    let mut out = format!(
        r#"library ({name}) {{
  delay_model : table_lookup;
  time_unit : "1ps";
  capacitive_load_unit (1, ff);
  voltage_unit : "1V";
  current_unit : "1mA";
  pulling_resistance_unit : "1kohm";
  leakage_power_unit : "1nW";
"#
    );
    let s = t.slew;
    for (attr, value) in [
        ("nom_voltage", sweep.corner.voltage),
        ("nom_temperature", sweep.corner.temperature),
        ("input_threshold_pct_rise", t.input_rise),
        ("input_threshold_pct_fall", t.input_fall),
        ("output_threshold_pct_rise", t.output_rise),
        ("output_threshold_pct_fall", t.output_fall),
        ("slew_lower_threshold_pct_rise", s.lower_rise),
        ("slew_upper_threshold_pct_rise", s.upper_rise),
        ("slew_lower_threshold_pct_fall", s.lower_fall),
        ("slew_upper_threshold_pct_fall", s.upper_fall),
        ("slew_derate_from_library", s.derate),
    ] {
        writeln!(out, "  {attr} : {value:.16e};").unwrap();
    }
    let slews = numbers(sweep.slews_ps.iter().copied());
    writeln!(
        out,
        r#"  lu_table_template (delay_slew) {{
    variable_1 : input_net_transition;
    variable_2 : total_output_net_capacitance;
    index_1 ("{slews}");
    index_2 ("{}");
  }}
  power_lut_template (power_slew_load) {{
    variable_1 : input_transition_time;
    variable_2 : total_output_net_capacitance;
    index_1 ("{slews}");
    index_2 ("{}");
  }}
  lu_table_template (pulse_width) {{
    variable_1 : related_pin_transition;
    index_1 ("{slews}");
  }}
  lu_table_template (constraint) {{
    variable_1 : related_pin_transition;
    variable_2 : constrained_pin_transition;
    index_1 ("{slews}");
    index_2 ("{slews}");
  }}"#,
        numbers(sweep.loads_ff.iter().copied()),
        numbers(sweep.loads_ff.iter().copied())
    )
    .unwrap();
    out
}

/// Write a cell: its `ff` or `latch` group when it has one, its leakage
/// groups, then each pin with its capacitance, function, timing and power
/// groups.
pub(super) fn cell(
    out: &mut String,
    cell: &Cell,
    group: &Group,
    state: Option<&Group>,
    sweep: &Sweep,
    Tables {
        caps,
        timings,
        constraints,
        leakage,
        powers,
    }: Tables,
) {
    writeln!(out, "  cell ({}) {{", cell.name).unwrap();
    if let Some(state) = state {
        state_group(out, state);
    }
    if let Some(leakage) = leakage {
        leakage_groups(out, &leakage);
    }
    for (pin, source) in cell.pins.iter().zip(groups(&group.items, "pin")) {
        writeln!(out, "    pin ({}) {{", pin.name).unwrap();
        if pin.direction == Direction::Input {
            let cap = caps[pin.name.as_str()];
            writeln!(
                out,
                "      direction : input;\n      capacitance : {cap:.16e};"
            )
            .unwrap();
            for check in constraints.iter().filter(|c| c.pin == pin.name) {
                constraint(out, check, sweep.slews_ps.len());
            }
        } else {
            out.push_str("      direction : output;\n");
            // A three-state output states what it loads a net with while
            // released.
            if let Some(cap) = caps.get(pin.name.as_str()) {
                writeln!(out, "      capacitance : {cap:.16e};").unwrap();
            }
            // Keep the original expressions, including their quoting and
            // precedence.
            for name in ["function", "three_state"] {
                for item in &source.items {
                    if let Item::Attr(a) = item {
                        if a.name == name {
                            writeln!(out, "      {name} : {};", a.value.text).unwrap();
                        }
                    }
                }
            }
            for arc in timings.iter().filter(|a| a.pin == pin.name) {
                timing(out, arc, sweep.loads_ff.len());
            }
        }
        // A flip-flop's clock pin or a latch's enable pin carries the
        // energy of its own edges.
        for arc in powers.iter().filter(|p| p.pin == pin.name) {
            internal_power(out, arc, sweep.loads_ff.len());
        }
        out.push_str("    }\n");
    }
    out.push_str("  }\n");
}

// The ff or latch group as the skeleton wrote it: its state names and
// attributes.
fn state_group(out: &mut String, state: &Group) {
    let names: Vec<_> = state.args.iter().map(|arg| arg.text).collect();
    writeln!(out, "    {} ({}) {{", state.name, names.join(", ")).unwrap();
    for item in &state.items {
        if let Item::Attr(a) = item {
            writeln!(out, "      {} : {};", a.name, a.value.text).unwrap();
        }
    }
    out.push_str("    }\n");
}

// The library declares nanowatts. The largest state's leakage stands in
// when no `when` condition holds.
fn leakage_groups(out: &mut String, leakage: &Leakage) {
    writeln!(
        out,
        "    cell_leakage_power : {:.16e};",
        leakage.largest * 1e9
    )
    .unwrap();
    for (when, watts) in &leakage.states {
        writeln!(
            out,
            "    leakage_power () {{\n      when : \"{when}\";\n      value : {:.16e};\n    }}",
            watts * 1e9
        )
        .unwrap();
    }
}

fn internal_power(out: &mut String, arc: &Power, columns: usize) {
    write!(
        out,
        "      internal_power () {{\n        related_pin : \"{}\";",
        arc.related
    )
    .unwrap();
    if let Some(when) = &arc.when {
        write!(out, "\n        when : \"{when}\";").unwrap();
    }
    for (name, values) in [("rise_power", &arc.rise), ("fall_power", &arc.fall)] {
        // A group states the one edge its stored bit lets the output take.
        if let Some(values) = values {
            write!(
                out,
                "\n        {name} (power_slew_load) {{\n          values ({});\n        }}",
                rows(values, columns)
            )
            .unwrap();
        }
    }
    out.push_str("\n      }\n");
}

fn timing(out: &mut String, arc: &Timing, columns: usize) {
    let sense = match arc.sense {
        TimingSense::PositiveUnate => "positive_unate",
        TimingSense::NegativeUnate => "negative_unate",
        TimingSense::NonUnate => "non_unate",
    };
    writeln!(
        out,
        r#"      timing () {{
        related_pin : "{}";
        timing_type : {};
        timing_sense : {sense};"#,
        arc.related, arc.timing_type
    )
    .unwrap();
    // An arc that states one edge alone holds that edge's measurement per
    // point, where another holds a rise and a fall pair.
    let paired = arc.alone.is_none();
    for (name, edge, slew) in [
        ("cell_rise", Rise, false),
        ("cell_fall", Fall, false),
        ("rise_transition", Rise, true),
        ("fall_transition", Fall, true),
    ] {
        // A released output has no transition of its own: its measured slew
        // is zero, and OpenSTA warns when the tables are absent.
        if arc.alone.is_some_and(|alone| alone != edge) {
            continue;
        }
        let values: Vec<_> = arc
            .values
            .iter()
            .skip(usize::from(paired && edge == Fall))
            .step_by(if paired { 2 } else { 1 })
            .map(|m| if slew { m.slew_ps } else { m.delay_ps })
            .collect();
        writeln!(
            out,
            "        {name} (delay_slew) {{\n          values ({});\n        }}",
            rows(&values, columns)
        )
        .unwrap();
    }
    out.push_str("      }\n");
}

fn constraint(out: &mut String, check: &Constraint, columns: usize) {
    writeln!(
        out,
        r#"      timing () {{
        related_pin : "{}";
        timing_type : {};"#,
        check.related, check.timing_type
    )
    .unwrap();
    let template = if check.timing_type == "min_pulse_width" {
        "pulse_width"
    } else {
        "constraint"
    };
    for (name, values) in [
        ("rise_constraint", &check.rise),
        ("fall_constraint", &check.fall),
    ] {
        // A recovery or removal check states its release edge alone.
        if let Some(values) = values {
            writeln!(
                out,
                "        {name} ({template}) {{\n          values ({});\n        }}",
                rows(values, columns)
            )
            .unwrap();
        }
    }
    out.push_str("      }\n");
}
