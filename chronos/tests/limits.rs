//! Minimum pulse width and minimum period, on libraries written by hand.

use std::error::Error;

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{
    self, ClockLimits, LimitKind, LimitStatus, TimingConstraints, TimingResult, UncheckedReason,
};

type R<T> = Result<T, Box<dyn Error>>;

use LimitKind::{HighPulse, LowPulse, Period};

/// A buffer whose output rises 30 ps and falls 18 ps after its input, an
/// inverter, a gate whose output only rises, and a cell `LOAD` whose pin `CK`
/// is `pin`, in a library of time unit `unit`.
fn library_of(unit: &str, pin: &str) -> String {
    let arc = |attributes: &str, rise: u32, fall: u32| {
        format!(
            "timing () {{ related_pin : \"A\"; {attributes}
               cell_rise (scalar) {{ values (\"{rise}\"); }} cell_fall (scalar) {{ values (\"{fall}\"); }}
               rise_transition (scalar) {{ values (\"40\"); }} fall_transition (scalar) {{ values (\"20\"); }} }}"
        )
    };
    let cell = |name: &str, function: &str, timing: String| {
        format!(
            "cell ({name}) {{ pin (A) {{ direction : input; }}
               pin (Z) {{ direction : output; function : \"{function}\"; {timing} }} }}"
        )
    };
    format!(
        "library (limits) {{
           time_unit : \"{unit}\"; capacitive_load_unit (1, ff); voltage_unit : \"1V\";
           current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); leakage_power_unit : \"1nW\";
           lu_table_template (width) {{ variable_1 : related_pin_transition; index_1 (\"0, 100\"); }}
           lu_table_template (load) {{ variable_1 : total_output_net_capacitance; index_1 (\"0, 100\"); }}
           {} {} {}
           cell (LOAD) {{ pin (CK) {{ direction : input; {pin} }} pin (O) {{ direction : input; }} }}
         }}",
        cell("BUF", "A", arc("timing_sense : positive_unate;", 30, 18)),
        cell("INV", "A'", arc("timing_sense : negative_unate;", 14, 11)),
        cell(
            "PULSE",
            "A",
            arc("timing_type : combinational_rise; timing_sense : positive_unate;", 5, 5)
        ),
    )
}

/// `u` on the clock port, `b` behind the buffer and `n` behind the buffer
/// and the inverter.
const NETLIST: &str = "module top (clk, d);
  input clk, d;
  wire w, x;
  BUF b0 (.A(clk), .Z(w));
  INV i0 (.A(w), .Z(x));
  LOAD u (.CK(clk));
  LOAD b (.CK(w));
  LOAD n (.CK(x));
endmodule
";

/// A clock of 100 ps high from 0 to 40 ps, with a source transition of 25 ps.
const CLOCK: &str = "create_clock -name clk -period 100 -waveform {0 40} [get_ports clk]
set_input_transition 25 [get_ports clk]
";

const PROPAGATED: &str = "set_propagated_clock [get_clocks clk]\n";

fn timed(library: &str, netlist: &str, constraints: &str) -> R<TimingResult> {
    let library = Library::from_ast(&parse_library(library)?)?;
    let parsed = parse(netlist)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(constraints, &netlist, &library)?)?;
    Ok(sta::analyze(&netlist, &constraints)?)
}

/// The limits of `NETLIST` with the pin `pin` under a propagated clock.
fn propagated(pin: &str) -> R<ClockLimits> {
    let sdc = format!("{CLOCK}{PROPAGATED}");
    Ok(timed(&library_of("1ps", pin), NETLIST, &sdc)?.clock_limits)
}

/// The required and the actual value of every check of `pin`.
fn values(limits: &ClockLimits, pin: &str, kind: LimitKind) -> Vec<(f64, f64)> {
    limits
        .checks
        .iter()
        .filter(|check| check.pin == pin && check.kind == kind)
        .map(|check| {
            assert_eq!(check.clock, "clk");
            assert!((check.slack - (check.actual - check.required)).abs() < 1e-9);
            (check.required, check.actual)
        })
        .collect()
}

const BOTH: &str = "min_pulse_width_high : 35; min_pulse_width_low : 50;";

#[test]
fn a_high_and_a_low_pulse_pass_or_fail_on_the_delays_of_the_clock_tree() -> R<()> {
    let limits = propagated(BOTH)?;
    // On the port the clock is high for 40 ps and low for 60 ps: both pass.
    assert_eq!(values(&limits, "u/CK", HighPulse), [(35.0, 40.0)]);
    assert_eq!(values(&limits, "u/CK", LowPulse), [(50.0, 60.0)]);
    // The buffer's output rises 30 ps and falls 18 ps late: 12 ps less high,
    // which fails, and 12 ps more low, which passes.
    assert_eq!(values(&limits, "b/CK", HighPulse), [(35.0, 28.0)]);
    assert_eq!(values(&limits, "b/CK", LowPulse), [(50.0, 72.0)]);
    // The inverter rises 14 ps after the buffer falls (58) and falls 11 ps
    // after it rises (41): high from 58 to 141, low from 41 to 58.
    assert_eq!(values(&limits, "n/CK", HighPulse), [(35.0, 83.0 - 14.0)]);
    assert_eq!(values(&limits, "n/CK", LowPulse), [(50.0, 31.0)]);
    assert!(limits.unchecked.is_empty());
    assert_eq!(limits.status(), LimitStatus::Violated);
    Ok(())
}

#[test]
fn an_inverted_clock_swaps_which_phase_each_limit_applies_to() -> R<()> {
    let limits = timed(&library_of("1ps", BOTH), NETLIST, CLOCK)?.clock_limits;
    // An ideal clock: no delay, the phases of the waveform.
    assert_eq!(values(&limits, "b/CK", HighPulse), [(35.0, 40.0)]);
    assert_eq!(values(&limits, "b/CK", LowPulse), [(50.0, 60.0)]);
    assert_eq!(values(&limits, "n/CK", HighPulse), [(35.0, 60.0)]);
    assert_eq!(values(&limits, "n/CK", LowPulse), [(50.0, 40.0)]);
    Ok(())
}

#[test]
fn latencies_move_the_edges_and_uncertainty_does_not() -> R<()> {
    let latency = "set_clock_latency -source -early -rise 2 [get_clocks clk]
set_clock_latency -source -late -rise 11 [get_clocks clk]
set_clock_latency -source -early -fall 13 [get_clocks clk]
set_clock_latency -source -late -fall 16 [get_clocks clk]
set_clock_latency -max -rise 8 [get_clocks clk]
set_clock_latency -min -rise 4 [get_clocks clk]
set_clock_latency -max -fall 9 [get_clocks clk]
set_clock_latency -min -fall 6 [get_clocks clk]
set_clock_uncertainty 7 [get_clocks clk]
";
    let library = library_of("1ps", BOTH);
    let ideal = timed(&library, NETLIST, &format!("{CLOCK}{latency}"))?.clock_limits;
    // High: the late rise (11 + 8) to the early fall (40 + 13 + 6). Low: the
    // late fall (40 + 16 + 9) to the next early rise (100 + 2 + 4).
    assert_eq!(values(&ideal, "u/CK", HighPulse), [(35.0, 40.0)]);
    assert_eq!(values(&ideal, "u/CK", LowPulse), [(50.0, 41.0)]);
    assert_eq!(values(&ideal, "b/CK", LowPulse), [(50.0, 41.0)]);
    // A propagated clock has its network in place of the network latency:
    // high from 11 + 30 to 40 + 13 + 18 at the buffer's output, plus the 3 ps
    // by which the edges' early and late arrivals differ at least.
    let sdc = format!("{CLOCK}{PROPAGATED}{latency}");
    let propagated = timed(&library, NETLIST, &sdc)?.clock_limits;
    assert_eq!(values(&propagated, "b/CK", HighPulse), [(35.0, 33.0)]);
    assert_eq!(values(&propagated, "u/CK", LowPulse), [(50.0, 49.0)]);
    Ok(())
}

#[test]
fn without_the_pessimism_removal_the_widths_are_the_early_and_late_ones() -> R<()> {
    let library = Library::from_ast(&parse_library(&library_of("1ps", BOTH))?)?;
    let parsed = parse(NETLIST)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let text = format!(
        "{CLOCK}{PROPAGATED}set_clock_latency -source -early 2 [get_clocks clk]
set_clock_latency -source -late 11 [get_clocks clk]\n"
    );
    let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    for (clock_reconvergence, width) in [(true, 40.0), (false, 31.0)] {
        let options = sta::AnalysisOptions {
            clock_reconvergence,
            ..Default::default()
        };
        let result = sta::analyze_with_options(&netlist, &constraints, None, &options)?;
        assert_eq!(
            values(&result.clock_limits, "u/CK", HighPulse),
            [(35.0, width)]
        );
    }
    Ok(())
}

#[test]
fn a_minimum_period_passes_or_fails_against_the_clocks_period() -> R<()> {
    let passing = propagated("min_period : 90;")?;
    assert_eq!(values(&passing, "n/CK", Period), [(90.0, 100.0)]);
    assert_eq!(passing.status(), LimitStatus::Met);
    let failing = propagated("min_period : 120;")?;
    assert_eq!(values(&failing, "u/CK", Period), [(120.0, 100.0)]);
    assert_eq!(failing.status(), LimitStatus::Violated);
    Ok(())
}

#[test]
fn every_form_is_read_and_the_largest_applies() -> R<()> {
    // Pin groups, conditional ones included.
    let groups = propagated(
        "min_pulse_width () { constraint_high : 20; constraint_low : 21; when : \"O\"; }
         min_pulse_width () { constraint_high : 22; when : \"!O\"; }
         minimum_period () { constraint : 80; when : \"O\"; }
         minimum_period () { constraint : 85; when : \"!O\"; }",
    )?;
    assert_eq!(values(&groups, "u/CK", HighPulse), [(22.0, 40.0)]);
    assert_eq!(values(&groups, "u/CK", LowPulse), [(21.0, 60.0)]);
    assert_eq!(values(&groups, "u/CK", Period), [(85.0, 100.0)]);

    // Timing groups: rise is the high pulse and fall the low one, read at
    // the transition of the edge that opens the pulse; 40 and 20 ps behind
    // the buffer.
    let arcs = "timing () { related_pin : \"CK\"; timing_type : min_pulse_width;
                  rise_constraint (width) { values (\"10, 110\"); }
                  fall_constraint (width) { values (\"20, 120\"); } }
                timing () { timing_type : minimum_period;
                  rise_constraint (scalar) { values (\"70\"); }
                  fall_constraint (scalar) { values (\"75\"); } }";
    let timing = propagated(arcs)?;
    assert_eq!(values(&timing, "u/CK", HighPulse), [(35.0, 40.0)]);
    assert_eq!(values(&timing, "u/CK", LowPulse), [(45.0, 60.0)]);
    assert_eq!(values(&timing, "b/CK", HighPulse), [(50.0, 28.0)]);
    assert_eq!(values(&timing, "b/CK", LowPulse), [(40.0, 72.0)]);
    assert_eq!(values(&timing, "u/CK", Period), [(75.0, 100.0)]);

    // Together: the largest, and a minimum_period group supersedes the
    // min_period attribute.
    let all = propagated(&format!(
        "min_pulse_width_high : 36; min_pulse_width_low : 30; min_period : 99;
         min_pulse_width () {{ constraint_low : 31; }}
         minimum_period () {{ constraint : 72; }} {arcs}"
    ))?;
    assert_eq!(values(&all, "u/CK", HighPulse), [(36.0, 40.0)]);
    assert_eq!(values(&all, "u/CK", LowPulse), [(45.0, 60.0)]);
    assert_eq!(values(&all, "u/CK", Period), [(75.0, 100.0)]);
    Ok(())
}

#[test]
fn the_limits_are_in_the_time_unit_of_the_library() -> R<()> {
    let library = library_of(
        "1ns",
        "min_pulse_width_high : 2; min_period : 3; min_pulse_width () { constraint_low : 4; }",
    );
    let library = Library::from_ast(&parse_library(&library)?)?;
    let pin = library
        .cell("LOAD")
        .and_then(|cell| cell.pin("CK"))
        .ok_or("no pin")?;
    assert_eq!(pin.min_pulse_width_high, Some(2000.0));
    assert_eq!(pin.min_period, Some(3000.0));
    assert_eq!(pin.min_pulse_width[0].constraint_low, Some(4000.0));
    Ok(())
}

#[test]
fn a_design_without_limits_says_so() -> R<()> {
    let limits = propagated("")?;
    assert_eq!(limits, ClockLimits::default());
    assert_eq!(limits.status(), LimitStatus::NoLimits);
    Ok(())
}

fn reasons(limits: &ClockLimits) -> Vec<(&str, LimitKind, UncheckedReason)> {
    limits
        .unchecked
        .iter()
        .map(|limit| (limit.pin.as_str(), limit.kind, limit.reason))
        .collect()
}

#[test]
fn a_limit_that_cannot_be_checked_does_not_pass() -> R<()> {
    let netlist = "module top (clk, d);
  input clk, d;
  wire p;
  PULSE g (.A(clk), .Z(p));
  LOAD ok (.CK(clk));
  LOAD data (.CK(d));
  LOAD open (.O(d));
  LOAD rises (.CK(p));
endmodule
";
    let library = library_of("1ps", "min_pulse_width_high : 5; min_period : 5;");
    let sdc = format!(
        "{CLOCK}set_input_delay -clock clk 1 [get_ports d]\nset_input_transition 5 [get_ports d]\n"
    );
    let limits = timed(&library, netlist, &sdc)?.clock_limits;
    assert!(limits.checks.iter().all(|check| check.slack > 0.0));
    assert_eq!(limits.status(), LimitStatus::Unchecked);
    use UncheckedReason::{MissingEdge, NoClock, Unconnected};
    assert_eq!(
        reasons(&limits),
        [
            ("data/CK", HighPulse, NoClock),
            ("data/CK", Period, NoClock),
            ("open/CK", HighPulse, Unconnected),
            ("open/CK", Period, Unconnected),
            ("rises/CK", HighPulse, MissingEdge),
        ]
    );
    // The period needs no pair of edges.
    assert_eq!(values(&limits, "rises/CK", Period), [(5.0, 100.0)]);

    // Without any clock, every limit is unchecked.
    let limits = timed(&library, netlist, "")?.clock_limits;
    assert!(limits.checks.is_empty());
    assert_eq!(limits.status(), LimitStatus::Unchecked);
    Ok(())
}

#[test]
fn a_timing_group_the_analysis_cannot_read_is_listed() -> R<()> {
    let other = propagated(
        "timing () { related_pin : \"O\"; timing_type : min_pulse_width;
           rise_constraint (scalar) { values (\"5\"); } }",
    )?;
    assert!(other.checks.is_empty());
    assert_eq!(
        reasons(&other)[0],
        ("b/CK", HighPulse, UncheckedReason::OtherRelatedPin)
    );
    let variable = propagated(
        "min_pulse_width_low : 5;
         timing () { related_pin : \"CK\"; timing_type : min_pulse_width;
           fall_constraint (load) { values (\"5, 6\"); } }",
    )?;
    // The constant beside the table is checked, the table listed.
    assert_eq!(values(&variable, "u/CK", LowPulse), [(5.0, 60.0)]);
    assert_eq!(variable.unchecked.len(), 3);
    assert_eq!(variable.status(), LimitStatus::Unchecked);
    Ok(())
}

#[test]
fn a_period_table_is_read_at_the_slew_of_each_source_edge() -> R<()> {
    // Either source edge can make the output of `x` rise: after 10 ps of
    // slew from the positive arc, 90 ps from the negative one.
    let arc = |sense: &str, rise: u32| {
        format!(
            "timing () {{ related_pin : \"A\"; timing_sense : {sense};
               cell_rise (scalar) {{ values (\"1\"); }} cell_fall (scalar) {{ values (\"1\"); }}
               rise_transition (scalar) {{ values (\"{rise}\"); }}
               fall_transition (scalar) {{ values (\"20\"); }} }}"
        )
    };
    let xor = format!(
        "cell (X) {{ pin (A) {{ direction : input; }}
           pin (Z) {{ direction : output; function : \"A\";
             {} {} }} }}
         cell (LOAD)",
        arc("positive_unate", 10),
        arc("negative_unate", 90)
    );
    let pin = "timing () { timing_type : minimum_period;
                 rise_constraint (width) { values (\"150, 50\"); } }";
    let library = library_of("1ps", pin).replace("cell (LOAD)", &xor);
    let netlist = "module top (clk, d);
  input clk, d;
  wire w;
  X x (.A(clk), .Z(w));
  LOAD u (.CK(w));
endmodule
";
    let limits = timed(&library, netlist, &format!("{CLOCK}{PROPAGATED}"))?.clock_limits;
    assert_eq!(values(&limits, "u/CK", Period), [(140.0, 100.0)]);
    assert_eq!(limits.status(), LimitStatus::Violated);
    Ok(())
}

#[test]
fn a_passing_period_does_not_hide_a_table_of_a_missing_edge() -> R<()> {
    let netlist = "module top (clk, d);
  input clk, d;
  wire p;
  PULSE g (.A(clk), .Z(p));
  LOAD rises (.CK(p));
endmodule
";
    let library = library_of(
        "1ps",
        "min_period : 50; timing () { timing_type : minimum_period;
           fall_constraint (width) { values (\"150, 50\"); } }",
    );
    let limits = timed(&library, netlist, CLOCK)?.clock_limits;
    assert_eq!(values(&limits, "rises/CK", Period), [(50.0, 100.0)]);
    assert_eq!(
        reasons(&limits),
        [("rises/CK", Period, UncheckedReason::MissingEdge)]
    );
    assert_eq!(limits.status(), LimitStatus::Unchecked);
    Ok(())
}

#[test]
fn ideal_network_latency_is_paid_once_where_branches_reconverge() -> R<()> {
    // `g` has a check against its clock input, so its branch pays the
    // network latency there; the direct branch pays it at `u`.
    let gate = "cell (GATE) { pin (CK) { direction : input; clock : true; }
         pin (EN) { direction : input;
           timing () { related_pin : \"CK\"; timing_type : setup_rising;
             rise_constraint (scalar) { values (\"1\"); }
             fall_constraint (scalar) { values (\"1\"); } } }
         pin (Z) { direction : output; function : \"CK\";
           timing () { related_pin : \"CK\"; timing_sense : positive_unate;
             cell_rise (scalar) { values (\"1\"); } cell_fall (scalar) { values (\"1\"); }
             rise_transition (scalar) { values (\"1\"); }
             fall_transition (scalar) { values (\"1\"); } } } }
       cell (OR) { pin (A) { direction : input; } pin (B) { direction : input; }
         pin (Z) { direction : output; function : \"A+B\";
           timing () { related_pin : \"A\"; timing_sense : positive_unate;
             cell_rise (scalar) { values (\"1\"); } cell_fall (scalar) { values (\"1\"); }
             rise_transition (scalar) { values (\"1\"); }
             fall_transition (scalar) { values (\"1\"); } }
           timing () { related_pin : \"B\"; timing_sense : positive_unate;
             cell_rise (scalar) { values (\"1\"); } cell_fall (scalar) { values (\"1\"); }
             rise_transition (scalar) { values (\"1\"); }
             fall_transition (scalar) { values (\"1\"); } } } }
       cell (LOAD)";
    let library =
        library_of("1ps", "clock : true; min_pulse_width_high : 35;").replace("cell (LOAD)", gate);
    let netlist = "module top (clk, d);
  input clk, d;
  wire g, w;
  GATE g0 (.CK(clk), .EN(d), .Z(g));
  OR o (.A(clk), .B(g), .Z(w));
  LOAD u (.CK(w));
endmodule
";
    for latency in [10, -10] {
        let sdc = format!("{CLOCK}set_clock_latency {latency} [get_clocks clk]\n");
        let limits = timed(&library, netlist, &sdc)?.clock_limits;
        assert_eq!(values(&limits, "u/CK", HighPulse), [(35.0, 40.0)]);
    }
    Ok(())
}

#[test]
fn coincident_edges_leave_the_pulse_widths_unchecked() -> R<()> {
    let library = library_of("1ps", "min_pulse_width_high : 5; min_period : 5;");
    let netlist = "module top (clk);
  input clk;
  LOAD u (.CK(clk));
endmodule
";
    for waveform in ["0 100", "20 20"] {
        let sdc = format!(
            "create_clock -name clk -period 100 -waveform {{{waveform}}} [get_ports clk]
set_input_transition 25 [get_ports clk]\n"
        );
        let limits = timed(&library, netlist, &sdc)?.clock_limits;
        assert_eq!(values(&limits, "u/CK", Period), [(5.0, 100.0)]);
        assert_eq!(
            reasons(&limits),
            [("u/CK", HighPulse, UncheckedReason::DegenerateWaveform)]
        );
        assert_eq!(limits.status(), LimitStatus::Unchecked);
    }
    Ok(())
}

#[test]
fn a_clock_without_a_positive_period_is_refused() -> R<()> {
    let library = Library::from_ast(&parse_library(&library_of("1ps", "min_period : 5;"))?)?;
    let parsed = parse(NETLIST)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(CLOCK, &netlist, &library)?)?;
    for period in [0.0, -100.0] {
        let mut constraints = constraints.clone();
        for clock in constraints.clocks.values_mut() {
            clock.period = period;
        }
        assert_eq!(
            sta::analyze(&netlist, &constraints).unwrap_err(),
            sta::StaError::NonPositivePeriod {
                clock: "clk".to_owned()
            }
        );
    }
    Ok(())
}
