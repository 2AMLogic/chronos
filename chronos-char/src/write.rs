//! Liberty Reference Manual R-2020.09, library, lu_table_template, cell,
//! pin and timing groups. Only the scalar combinational subset we measure.

use super::{groups, Sweep, Thresholds, Timing};
use chronos::liberty::{Cell, Direction, Group, Item, TimingSense};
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
    writeln!(
        out,
        r#"  lu_table_template (delay_slew) {{
    variable_1 : input_net_transition;
    variable_2 : total_output_net_capacitance;
    index_1 ("{}");
    index_2 ("{}");
  }}"#,
        numbers(sweep.slews_ps.iter().copied()),
        numbers(sweep.loads_ff.iter().copied())
    )
    .unwrap();
    out
}

pub(super) fn cell(
    out: &mut String,
    cell: &Cell,
    group: &Group,
    caps: &BTreeMap<&str, f64>,
    timings: &[Timing],
    columns: usize,
) {
    writeln!(out, "  cell ({}) {{", cell.name).unwrap();
    for (pin, source) in cell.pins.iter().zip(groups(&group.items, "pin")) {
        writeln!(out, "    pin ({}) {{", pin.name).unwrap();
        if pin.direction == Direction::Input {
            let cap = caps[pin.name.as_str()];
            writeln!(
                out,
                "      direction : input;\n      capacitance : {cap:.16e};"
            )
            .unwrap();
        } else {
            out.push_str("      direction : output;\n");
            // Keep the original expression, including its quoting and precedence.
            for item in &source.items {
                if let Item::Attr(a) = item {
                    if a.name == "function" {
                        writeln!(out, "      function : {};", a.value.text).unwrap();
                    }
                }
            }
            for arc in timings.iter().filter(|a| a.output == pin.name) {
                timing(out, arc, columns);
            }
        }
        out.push_str("    }\n");
    }
    out.push_str("  }\n");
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
        timing_type : combinational;
        timing_sense : {sense};"#,
        arc.input
    )
    .unwrap();
    for (name, edge, slew) in [
        ("cell_rise", 0, false),
        ("cell_fall", 1, false),
        ("rise_transition", 0, true),
        ("fall_transition", 1, true),
    ] {
        writeln!(out, "        {name} (delay_slew) {{").unwrap();
        let rows = arc
            .values
            .chunks_exact(2 * columns)
            .map(|row| {
                let values =
                    row.iter()
                        .skip(edge)
                        .step_by(2)
                        .map(|m| if slew { m.slew_ps } else { m.delay_ps });
                format!(r#""{}""#, numbers(values))
            })
            .collect::<Vec<_>>();
        writeln!(
            out,
            "          values ({});",
            rows.join(", \\\n                  ")
        )
        .unwrap();
        out.push_str("        }\n");
    }
    out.push_str("      }\n");
}
