//! Times `chronos::sta` on a chain whose `-through` exceptions double the
//! states a vertex keeps at every stage.
//!
//! ```text
//! cargo run --release -p chronos-harness --example exception_growth -- [N ...]
//! cargo run --release -p chronos-harness --example exception_growth -- --limit <arrivals> [N ...]
//! ```
//!
//! A chain of N stages: the net `x_k` drives two buffers, `ua_k` and `ub_k`,
//! and a two-input gate joins them into `x_{k+1}`. `x_1` is the input port
//! `in` and `x_{N+1}` the output port `out`. The constraints hold one virtual
//! clock, an input and an output delay, and a
//! `set_false_path -through [get_pins ua_k/ZN]` for every stage. A path to
//! `x_{k+1}` has passed any subset of the buffers `ua_1` to `ua_k`, so a
//! vertex keeps twice as many states of the exceptions apart as the one
//! before, `2^N` at `g_N/ZN`, with an arrival per edge in each; the time and
//! the memory of one `analyze` call grow with them.
//!
//! `analyze` lets a vertex keep at most
//! `AnalysisOptions::DEFAULT_MAX_ARRIVALS_PER_VERTEX` arrivals under an
//! analysis, so a long enough chain ends in a `StaError::ArrivalBudget`
//! instead. `--limit` states another limit, as `analyze_with_options` takes
//! it: a large one shows the growth alone, a small one the refusal.
//!
//! For every N on the command line the analysis is run once, and the time it
//! took and the peak resident set of the process so far are printed, or the
//! error that ended it.

use std::error::Error;
use std::time::Instant;

use chronos::graph::build;
use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta;

const LIBRARY: &str = r#"
library (growth) {
  time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
  current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
  lu_table_template (t) { variable_1 : input_net_transition; index_1 ( "5.0, 50.0" ); }
  cell (BUF) {
    pin (A) { direction : input; capacitance : 2.0; }
    pin (ZN) {
      direction : output;
      timing () {
        related_pin : "A"; timing_sense : positive_unate;
        cell_rise (t) { values ( "20.0, 20.0" ); }
        cell_fall (t) { values ( "20.0, 20.0" ); }
        rise_transition (t) { values ( "10.0, 10.0" ); }
        fall_transition (t) { values ( "10.0, 10.0" ); }
      }
    }
  }
  cell (AND2) {
    pin (A) { direction : input; capacitance : 2.0; }
    pin (B) { direction : input; capacitance : 2.0; }
    pin (ZN) {
      direction : output;
      timing () {
        related_pin : "A"; timing_sense : positive_unate;
        cell_rise (t) { values ( "20.0, 20.0" ); }
        cell_fall (t) { values ( "20.0, 20.0" ); }
        rise_transition (t) { values ( "10.0, 10.0" ); }
        fall_transition (t) { values ( "10.0, 10.0" ); }
      }
      timing () {
        related_pin : "B"; timing_sense : positive_unate;
        cell_rise (t) { values ( "20.0, 20.0" ); }
        cell_fall (t) { values ( "20.0, 20.0" ); }
        rise_transition (t) { values ( "10.0, 10.0" ); }
        fall_transition (t) { values ( "10.0, 10.0" ); }
      }
    }
  }
}
"#;

/// The netlist of a chain of `stages` stages.
fn netlist(stages: usize) -> String {
    let mut src = String::from("module top (in, out);\n  input in;\n  output out;\n");
    src.push_str("  wire ");
    for k in 2..=stages {
        src.push_str(&format!("x{k}, "));
    }
    for k in 1..=stages {
        src.push_str(&format!(
            "a{k}, b{k}{}",
            if k == stages { ";\n" } else { ", " }
        ));
    }
    for k in 1..=stages {
        let input = if k == 1 {
            "in".to_owned()
        } else {
            format!("x{k}")
        };
        let output = if k == stages {
            "out".to_owned()
        } else {
            format!("x{}", k + 1)
        };
        src.push_str(&format!(
            "  BUF ua{k} (.A({input}), .ZN(a{k}));\n  BUF ub{k} (.A({input}), .ZN(b{k}));\n  AND2 g{k} (.A(a{k}), .B(b{k}), .ZN({output}));\n"
        ));
    }
    src.push_str("endmodule\n");
    src
}

fn main() -> Result<(), Box<dyn Error>> {
    let library = Library::from_ast(&parse_library(LIBRARY)?)?;
    let mut limit = None;
    let mut sizes = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--limit" {
            let value = args
                .next()
                .ok_or("--limit needs the number of arrivals a vertex may keep")?;
            limit = Some(value.parse::<usize>()?);
        } else {
            sizes.push(arg.parse::<usize>()?);
        }
    }
    let options = limit.map(|limit| sta::AnalysisOptions {
        max_arrivals_per_vertex: limit,
        ..sta::AnalysisOptions::default()
    });
    println!(
        "limit of arrivals per vertex: {}",
        limit.unwrap_or(sta::AnalysisOptions::DEFAULT_MAX_ARRIVALS_PER_VERTEX)
    );
    for stages in sizes {
        let netlist = link(&parse(&netlist(stages))?.modules[0], &library)?;
        let graph = build(&netlist)?;
        let mut sdc = String::from(
            "create_clock -name vclk -period 100\nset_input_delay 10 -clock vclk [get_ports in]\nset_input_transition 10 [get_ports in]\nset_output_delay 5 -clock vclk [get_ports out]\nset_load -pin_load 3 [get_ports out]\n",
        );
        for k in 1..=stages {
            sdc.push_str(&format!("set_false_path -through [get_pins ua{k}/ZN]\n"));
        }
        let constraints = sta::TimingConstraints::try_from(&sdc::parse(&sdc, &netlist, &library)?)?;
        let start = Instant::now();
        let result = match &options {
            Some(options) => {
                sta::analyze_with_options(&netlist, &graph, &constraints, None, options)
            }
            None => sta::analyze(&netlist, &graph, &constraints),
        };
        let elapsed = start.elapsed();
        let outcome = match &result {
            Ok(timing) => format!("{} paths", timing.paths.len()),
            Err(error) => format!("refused: {error}"),
        };
        println!(
            "N={stages} {:>10.3} ms {:>8.1} MB  {outcome}",
            elapsed.as_secs_f64() * 1e3,
            peak_rss_mb()
        );
    }
    Ok(())
}

/// The peak resident set size of this process in MB, from `/proc/self/status`;
/// zero where it cannot be read.
fn peak_rss_mb() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|rest| rest.trim().split(' ').next())
        .and_then(|kb| kb.parse::<f64>().ok())
        .map_or(0.0, |kb| kb / 1024.0)
}
