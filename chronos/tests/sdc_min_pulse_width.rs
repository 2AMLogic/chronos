//! `set_min_pulse_width`: what the reader takes and refuses, and what the
//! analysis does with a width where no clock can be checked against it.

use std::error::Error;

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse, NetId, Terminal};
use chronos::sdc::{self, ActiveLevel, PulseScope, PulseWidths};
use chronos::sta::{self, LimitKind, StaError, TimingConstraints, UncheckedReason};

const LIBRARY: &str = r#"
library (demo) {
  time_unit : "1ns"; capacitive_load_unit (1, pf); voltage_unit : "1V";
  current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
  cell (FF) {
    ff (IQ, IQN) { clocked_on : "CK"; next_state : "D"; }
    pin (CK) { direction : input; clock : true; capacitance : 0.001; }
    pin (D) {
      direction : input; capacitance : 0.001;
      timing () {
        related_pin : "CK"; timing_type : setup_rising;
        rise_constraint (scalar) { values ("0.005"); }
        fall_constraint (scalar) { values ("0.005"); }
      }
    }
  }
}
"#;

const NETLIST: &str = "module top (clk, d, other);
  input clk, d, other;
  FF u1 (.CK(clk), .D(d));
  FF u2 (.CK(other));
endmodule
";

const CLOCK: &str = "create_clock -name clk -period 10 [get_ports clk]\n";

#[test]
fn widths_are_read_in_the_library_unit_for_each_scope() -> Result<(), Box<dyn Error>> {
    let library = Library::from_ast(&parse_library(LIBRARY)?)?;
    let parsed = parse(NETLIST)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let text = format!(
        "{CLOCK}set_min_pulse_width 1.5
         set_min_pulse_width -high 2 [get_clocks clk]
         set_min_pulse_width [get_cells u1] -low 0
         set_min_pulse_width -low 0.25 [all_clocks]"
    );
    let constraints = sdc::parse(&text, &netlist, &library)?;
    let widths = &constraints.min_pulse_widths;
    let stated = |high, low| Some(PulseWidths { high, low });
    assert_eq!(
        widths.get(&PulseScope::Global).copied(),
        stated(Some(1500.0), Some(1500.0))
    );
    assert_eq!(
        widths.get(&PulseScope::Clock("clk".to_owned())).copied(),
        stated(Some(2000.0), Some(250.0))
    );
    assert_eq!(
        widths.get(&PulseScope::Instance(0)).copied(),
        stated(None, Some(0.0))
    );
    Ok(())
}

#[test]
fn what_cannot_be_read_is_an_error_at_its_token() -> Result<(), Box<dyn Error>> {
    let library = Library::from_ast(&parse_library(LIBRARY)?)?;
    let parsed = parse(NETLIST)?;
    let netlist = link(&parsed.modules[0], &library)?;
    // Each command and the text its error covers.
    for (command, at) in [
        ("set_min_pulse_width", ""),
        ("set_min_pulse_width [get_clocks clk]", ""),
        ("set_min_pulse_width 1 2", "2"),
        ("set_min_pulse_width 1 [get_clocks clk] 2", "2"),
        (
            "set_min_pulse_width 1 [get_clocks clk] [get_cells u1]",
            "[get_cells u1]",
        ),
        ("set_min_pulse_width wide", "wide"),
        ("set_min_pulse_width -1", "-1"),
        ("set_min_pulse_width -1 [all_clocks]", "-1"),
        ("set_min_pulse_width 1e999", "1e999"),
        ("set_min_pulse_width inf", "inf"),
        ("set_min_pulse_width 1 [get_ports clk]", "[get_ports clk]"),
        ("set_min_pulse_width 1 [current_design]", "current_design"),
        ("set_min_pulse_width -high -high 1", "-high"),
        ("set_min_pulse_width -high -low 1", "-low"),
        ("set_min_pulse_width -rise 1", "-rise"),
    ] {
        let text = format!("{CLOCK}{command}");
        let error = sdc::parse(&text, &netlist, &library).err().ok_or(command)?;
        let line = command;
        assert_eq!(error.span.start.line, 2, "{command}: {error}");
        let from = error.span.start.col as usize - 1;
        let to = error.span.end.col as usize - 1;
        assert_eq!(&line[from..to], at, "{command}: {error}");
    }
    Ok(())
}

#[test]
fn a_width_no_clock_reaches_is_listed_as_unchecked() -> Result<(), Box<dyn Error>> {
    let library = Library::from_ast(&parse_library(LIBRARY)?)?;
    let parsed = parse(NETLIST)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let analyze = |command: &str| -> Result<_, Box<dyn Error>> {
        let text = format!("{CLOCK}set_input_transition 0 [get_ports clk]\n{command}");
        let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
        Ok(sta::analyze(&netlist, &constraints)?.clock_limits)
    };
    let limits = analyze("set_min_pulse_width 1")?;
    assert_eq!(limits.checks.len(), 2);
    let unchecked: Vec<_> = limits
        .unchecked
        .iter()
        .map(|limit| (limit.pin.as_str(), limit.kind, limit.reason))
        .collect();
    assert_eq!(
        unchecked,
        [
            ("u2/CK", LimitKind::HighPulse, UncheckedReason::NoClock),
            ("u2/CK", LimitKind::LowPulse, UncheckedReason::NoClock),
        ]
    );
    // A clock's width is no limit of a pin the clock does not reach.
    let limits = analyze("set_min_pulse_width 1 [get_clocks clk]")?;
    assert_eq!(limits.checks.len(), 2);
    assert!(limits.unchecked.is_empty());
    Ok(())
}

/// Cells with no library pulse width: which of their pins take an SDC width.
const CELLS: &str = r#"
library (demo) {
  time_unit : "1ns"; capacitive_load_unit (1, pf); voltage_unit : "1V";
  current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
  cell (FF) {
    ff (IQ, IQN) { clocked_on : "CK"; next_state : "D"; }
    pin (CK) { direction : input; capacitance : 0.001; }
    pin (D) { direction : input; capacitance : 0.001; }
  }
  cell (LAT) {
    latch (IQ, IQN) { enable : "!G"; data_in : "D"; }
    pin (G) { direction : input; capacitance : 0.001; }
    pin (D) { direction : input; capacitance : 0.001; }
  }
  cell (MACRO) {
    pin (CK) { direction : input; capacitance : 0.001; }
    pin (D) {
      direction : input; capacitance : 0.001;
      timing () {
        related_pin : "CK"; timing_type : setup_rising;
        rise_constraint (scalar) { values ("0.005"); }
        fall_constraint (scalar) { values ("0.005"); }
      }
    }
  }
  cell (DIVIDED) {
    ff (IQ, IQN) { clocked_on : "inck"; next_state : "D"; }
    pin (CK) { direction : input; capacitance : 0.001; }
    pin (inck) { direction : internal; function : "CK"; }
    pin (D) { direction : input; capacitance : 0.001; }
  }
  cell (ALIASED) {
    ff (IQ, IQN) { clocked_on : "int2"; next_state : "D"; }
    pin (CK) { direction : input; capacitance : 0.001; }
    pin (int2) { direction : internal; function : "int1"; }
    pin (int1) { direction : internal; function : "CK"; }
    pin (D) { direction : input; capacitance : 0.001; }
  }
  cell (LOOPED) {
    ff (IQ, IQN) { clocked_on : "int1"; next_state : "D"; }
    pin (CK) { direction : input; capacitance : 0.001; }
    pin (int1) { direction : internal; function : "int2"; }
    pin (int2) { direction : internal; function : "int1"; }
    pin (D) { direction : input; capacitance : 0.001; }
  }
  cell (DECLARED) {
    pin (CK) { direction : input; clock : true; capacitance : 0.001; }
  }
  cell (RAM) {
    pin (CK) { direction : input; clock : true; capacitance : 0.001; }
    pin (CLKOUT) {
      direction : output; function : "CK";
      timing () {
        related_pin : "CK"; timing_sense : positive_unate;
        cell_rise (scalar) { values ("0.002"); }
        cell_fall (scalar) { values ("0.002"); }
        rise_transition (scalar) { values ("0.001"); }
        fall_transition (scalar) { values ("0.001"); }
      }
    }
  }
  cell (BUF) {
    pin (A) { direction : input; clock : true; capacitance : 0.001; }
    pin (Z) {
      direction : output; function : "A";
      timing () {
        related_pin : "A"; timing_sense : positive_unate;
        cell_rise (scalar) { values ("0.002"); }
        cell_fall (scalar) { values ("0.002"); }
        rise_transition (scalar) { values ("0.001"); }
        fall_transition (scalar) { values ("0.001"); }
      }
    }
  }
  cell (ICG) {
    clock_gating_integrated_cell : "latch_posedge";
    pin (CK) { direction : input; clock : true; capacitance : 0.001; }
    pin (EN) {
      direction : input; capacitance : 0.001;
      timing () {
        related_pin : "CK"; timing_type : setup_rising;
        rise_constraint (scalar) { values ("0.005"); }
        fall_constraint (scalar) { values ("0.005"); }
      }
    }
    pin (GCLK) {
      direction : output;
      timing () {
        related_pin : "CK"; timing_type : combinational; timing_sense : positive_unate;
        cell_rise (scalar) { values ("0.002"); }
        cell_fall (scalar) { values ("0.002"); }
        rise_transition (scalar) { values ("0.001"); }
        fall_transition (scalar) { values ("0.001"); }
      }
    }
  }
}
"#;

/// The pins checked and the limits left unchecked, each pin once per kind.
type Listed = (
    Vec<(String, LimitKind)>,
    Vec<(String, LimitKind, UncheckedReason)>,
);

fn listed(netlist: &str, command: &str) -> Result<Listed, Box<dyn Error>> {
    let library = Library::from_ast(&parse_library(CELLS)?)?;
    let parsed = parse(netlist)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let text = format!(
        "{CLOCK}set_propagated_clock [get_clocks clk]
         set_input_transition 0 [get_ports clk]\n{command}"
    );
    let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    let limits = sta::analyze(&netlist, &constraints)?.clock_limits;
    Ok((
        limits
            .checks
            .into_iter()
            .map(|check| (check.pin, check.kind))
            .collect(),
        limits
            .unchecked
            .into_iter()
            .map(|limit| (limit.pin, limit.kind, limit.reason))
            .collect(),
    ))
}

fn both(pin: &str) -> [(String, LimitKind); 2] {
    [LimitKind::HighPulse, LimitKind::LowPulse].map(|kind| (pin.to_owned(), kind))
}

#[test]
fn the_cell_says_which_pins_are_clock_pins() -> Result<(), Box<dyn Error>> {
    // No flip-flop or latch here has a timing group.
    let netlist = "module top (clk, d);
      input clk, d;
      FF f (.CK(clk), .D(d));
      LAT l (.G(clk), .D(d));
      MACRO m (.CK(clk), .D(d));
      DIVIDED v (.CK(clk), .D(d));
      DECLARED c (.CK(clk));
      ALIASED a (.CK(clk), .D(d));
      LOOPED o (.CK(clk), .D(d));
    endmodule";
    let (checks, unchecked) = listed(netlist, "set_min_pulse_width 1")?;
    let pins = ["a/CK", "c/CK", "f/CK", "l/G", "m/CK", "v/CK"];
    assert_eq!(checks, pins.map(both).concat());
    assert!(unchecked.is_empty(), "{unchecked:?}");
    Ok(())
}

#[test]
fn an_integrated_clock_gate_has_no_clock_pin() -> Result<(), Box<dyn Error>> {
    let netlist = "module top (clk, en, d);
      input clk, en, d;
      wire gclk;
      ICG g (.CK(clk), .EN(en), .GCLK(gclk));
      FF f (.CK(gclk), .D(d));
    endmodule";
    let (checks, unchecked) = listed(netlist, "set_min_pulse_width 1 [get_pins {g/CK f/CK}]")?;
    assert_eq!(checks, both("f/CK"));
    assert!(unchecked.is_empty(), "{unchecked:?}");
    Ok(())
}

#[test]
fn a_clock_buffer_input_is_no_clock_pin() -> Result<(), Box<dyn Error>> {
    let netlist = "module top (clk, d);
      input clk, d;
      wire buffered;
      BUF b (.A(clk), .Z(buffered));
      FF f (.CK(buffered), .D(d));
    endmodule";
    let (checks, unchecked) = listed(netlist, "set_min_pulse_width 1 [get_pins {b/A f/CK}]")?;
    assert_eq!(checks, both("f/CK"));
    assert!(unchecked.is_empty(), "{unchecked:?}");
    Ok(())
}

#[test]
fn a_disabled_feed_through_leaves_a_declared_clock_pin() -> Result<(), Box<dyn Error>> {
    let netlist = "module top (clk);
      input clk;
      wire out;
      RAM r (.CK(clk), .CLKOUT(out));
    endmodule";
    let width = "set_min_pulse_width 1 [get_pins r/CK]";
    let (checks, unchecked) = listed(netlist, width)?;
    assert!(checks.is_empty(), "{checks:?}");
    assert!(unchecked.is_empty(), "{unchecked:?}");
    for disable in [
        "set_disable_timing -from CK -to CLKOUT [get_cells r]",
        "set_disable_timing [get_cells r]",
    ] {
        let (checks, unchecked) = listed(netlist, &format!("{width}\n{disable}"))?;
        assert_eq!(checks, both("r/CK"), "{disable}");
        assert!(unchecked.is_empty(), "{unchecked:?}");
    }
    Ok(())
}

#[test]
fn an_unreadable_limit_sdc_replaces_is_not_reported_at_an_open_pin() -> Result<(), Box<dyn Error>> {
    let library = LIBRARY.replace(
        "clock : true; capacitance : 0.001; }",
        r#"clock : true; capacitance : 0.001;
      timing () {
        related_pin : "D"; timing_type : min_pulse_width;
        rise_constraint (scalar) { values ("0.005"); }
      }
    }"#,
    );
    let library = Library::from_ast(&parse_library(&library)?)?;
    let parsed = parse("module top (clk); input clk; FF f (.CK()); endmodule")?;
    let netlist = link(&parsed.modules[0], &library)?;
    let reasons = |command: &str| -> Result<Vec<_>, Box<dyn Error>> {
        let text = format!("{CLOCK}set_input_transition 0 [get_ports clk]\n{command}");
        let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
        let limits = sta::analyze(&netlist, &constraints)?.clock_limits;
        Ok(limits
            .unchecked
            .into_iter()
            .map(|limit| (limit.kind, limit.reason))
            .collect())
    };
    // Without SDC the library's limit stands, and what cannot be read of it.
    assert_eq!(
        reasons("")?,
        [(LimitKind::HighPulse, UncheckedReason::OtherRelatedPin)]
    );
    assert_eq!(
        reasons("set_min_pulse_width -high 1 [get_cells f]")?,
        [(LimitKind::HighPulse, UncheckedReason::Unconnected)]
    );
    Ok(())
}

#[test]
fn a_width_of_an_unconnected_clock_pin_is_unchecked() -> Result<(), Box<dyn Error>> {
    let omitted = "module top (clk, d);
      input clk, d;
      FF f (.D(d));
    endmodule";
    let open = "module top (clk, d);
      input clk, d;
      FF f (.CK(), .D(d));
    endmodule";
    for (netlist, command) in [
        (omitted, "set_min_pulse_width 1"),
        (omitted, "set_min_pulse_width 1 [get_cells f]"),
        (open, "set_min_pulse_width 1"),
        (open, "set_min_pulse_width 1 [get_cells f]"),
        (open, "set_min_pulse_width 1 [get_pins f/CK]"),
    ] {
        let (checks, unchecked) = listed(netlist, command)?;
        assert!(checks.is_empty(), "{command}");
        assert_eq!(
            unchecked,
            both("f/CK").map(|(pin, kind)| (pin, kind, UncheckedReason::Unconnected)),
            "{command}: {netlist}"
        );
    }
    // A clock's width is no limit of a pin no clock reaches.
    for netlist in [omitted, open] {
        let (checks, unchecked) = listed(netlist, "set_min_pulse_width 1 [get_clocks clk]")?;
        assert!(checks.is_empty() && unchecked.is_empty());
    }
    Ok(())
}

#[test]
fn the_analysis_refuses_a_width_that_is_not_a_width() -> Result<(), Box<dyn Error>> {
    let library = Library::from_ast(&parse_library(LIBRARY)?)?;
    let parsed = parse(NETLIST)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let text = format!("{CLOCK}set_input_transition 0 [get_ports clk]");
    let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    for level in [ActiveLevel::High, ActiveLevel::Low] {
        for width in [f64::NAN, f64::INFINITY, -1.0] {
            let mut constraints = constraints.clone();
            constraints
                .min_pulse_widths
                .set(PulseScope::Global, Some(level), width);
            let error = sta::analyze(&netlist, &constraints).err();
            let refused = match error {
                Some(StaError::NonFinite { .. }) => !width.is_finite(),
                Some(StaError::NegativePulseWidth { value, .. }) => value == width,
                _ => false,
            };
            assert!(refused, "{level:?} {width}: {error:?}");
        }
    }
    Ok(())
}

#[test]
fn the_analysis_refuses_a_scope_the_design_does_not_have() -> Result<(), Box<dyn Error>> {
    let library = Library::from_ast(&parse_library(LIBRARY)?)?;
    let parsed = parse(NETLIST)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let text = format!("{CLOCK}set_input_transition 0 [get_ports clk]");
    let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    let instances = netlist.instances.len();
    let pins = netlist.instances[0].pins.len();
    for scope in [
        PulseScope::Clock("clkk".into()),
        PulseScope::Instance(instances),
        PulseScope::Pin(Terminal::Pin {
            instance: instances,
            pin: 0,
        }),
        PulseScope::Pin(Terminal::Pin {
            instance: 0,
            pin: pins,
        }),
        PulseScope::Pin(Terminal::Port(NetId(0))),
    ] {
        let mut constraints = constraints.clone();
        constraints.min_pulse_widths.set(scope.clone(), None, 120.0);
        let error = sta::analyze(&netlist, &constraints).err();
        assert!(
            matches!(&error, Some(StaError::UnknownPulseScope { scope: at }) if *at == scope),
            "{scope:?}: {error:?}"
        );
    }
    Ok(())
}
