//! `set_min_pulse_width`: what the reader takes and refuses, and what the
//! analysis does with a width where no clock can be checked against it.

use std::error::Error;

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc::{self, PulseScope, PulseWidths};
use chronos::sta::{self, LimitKind, TimingConstraints, UncheckedReason};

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
