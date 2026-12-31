//! Control-pin paths and checks against captured and live OpenSTA 3.1.0 reports.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use chronos::graph;
use chronos::liberty::{self, Library};
use chronos::netlist::{self, LinkError};
use chronos::sta::{self, TimingConstraints};
use chronos::{sdc, sdf};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::TimingReport;

type R<T> = Result<T, Box<dyn Error>>;

const CASES: [(&str, &str); 7] = [
    ("three_state", "enable"),
    ("three_state", "disable"),
    ("three_state", "driving_cell"),
    ("set_reset", "clock_control"),
    ("set_reset", "ideal"),
    ("set_reset", "propagated"),
    ("set_reset", "unclocked"),
];

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/opensta/pin_controls")
        .join(name)
}

fn library() -> R<Library> {
    Ok(Library::from_ast(&liberty::parse(&fs::read_to_string(
        file("cells.lib"),
    )?)?)?)
}

fn differential(top: &str, case: &str, oracle: &TimingReport) -> R<()> {
    let library = library()?;
    let verilog = fs::read_to_string(file(&format!("{top}.v")))?;
    let design = netlist::parse(&verilog)?;
    let netlist = netlist::link(design.module(top).ok_or("missing top")?, &library)?;
    let sdc = fs::read_to_string(file(&format!("{case}.sdc")))?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&sdc, &netlist, &library)?)?;
    let timing = sta::analyze(&netlist, &constraints)?;
    let mut report = TimingReport::from_sta(top, &constraints, &timing);
    report.validate()?;
    oracle.validate()?;
    // OpenSTA prints an ideal capture network as one latency row followed
    // by the reference pin alone. Sum the expanded trace in those units.
    if case == "ideal" {
        for path in report
            .paths
            .iter_mut()
            .filter(|path| path.endpoint == "ff/SN")
        {
            let latency: f64 = path.capture_points.iter().map(|p| p.delay_ps).sum();
            path.capture_reference
                .as_mut()
                .ok_or("missing capture reference")?
                .latency_ps += latency;
            let mut pin = path.capture_points.pop().ok_or("missing reference pin")?;
            assert_eq!(pin.pin, "ff/RN");
            pin.delay_ps = 0.0;
            pin.slew_ps = None; // The oracle omits the ideal reference pin's slew.
            path.capture_points = vec![pin];
        }
    }
    let differences = compare(&report, oracle, Tolerance { ps: 1e-4, ff: 1e-4 });
    assert!(differences.is_empty(), "{case}: {differences}");

    let sdf = sdf::write(&netlist, &timing.annotations)?;
    match case {
        "enable" | "disable" | "driving_cell" => assert!(!sdf.contains("IOPATH EN Y")),
        "unclocked" | "clock_control" => assert!(!sdf.contains("TIMINGCHECK")),
        _ => {
            assert!(sdf.contains("(SETUP (posedge SN) (posedge RN) (12.000000::12.000000))"));
            assert!(sdf.contains("(HOLD (posedge SN) (posedge RN) (7.000000::7.000000))"));
            assert!(!sdf.contains("(negedge SN)"));
        }
    }
    Ok(())
}

#[test]
fn control_pin_timing_matches_the_captured_reports() -> R<()> {
    for (top, case) in CASES {
        let raw = fs::read_to_string(file(&format!("{case}.txt")))?;
        differential(top, case, &parse_report(&raw)?)?;
    }
    Ok(())
}

#[test]
fn control_pin_timing_matches_the_live_oracle() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!("skipping live control-pin comparisons: set OPENSTA_BIN or put sta on PATH");
        return Ok(());
    };
    for (top, case) in CASES {
        let run = StaRun::new(top)
            .liberty(file("cells.lib"))
            .verilog(file(&format!("{top}.v")))
            .sdc(file(&format!("{case}.sdc")));
        let out = sta.report(&run)?;
        assert!(out.errors.is_empty(), "{case}: {:?}", out.errors);
        differential(top, case, &out.report)?;
    }
    Ok(())
}

#[test]
fn unclocked_non_sequential_checks_leave_the_analysis_unchanged_even_with_a_bound() -> R<()> {
    let mut library = library()?;
    let verilog = fs::read_to_string(file("set_reset.v"))?;
    let design = netlist::parse(&verilog)?;
    let sdc = fs::read_to_string(file("unclocked.sdc"))?;
    let analyze = |lib: &Library, sdc: &str| -> R<_> {
        let netlist = netlist::link(&design.modules[0], lib)?;
        let constraints = TimingConstraints::try_from(&sdc::parse(sdc, &netlist, lib)?)?;
        Ok(sta::analyze(&netlist, &constraints)?)
    };
    let netlist = netlist::link(&design.modules[0], &library)?;
    let graph = graph::build(&netlist)?;
    let related = graph
        .vertices
        .iter()
        .find(|v| netlist.report_name(v.terminal) == "ff/RN")
        .unwrap();
    assert!(!related.clock && !related.is_start_point());
    let bounded = format!("{sdc}\nset_max_delay 40 -from [get_ports sn] -to [get_pins ff/SN]\n");
    let with = [analyze(&library, &sdc)?, analyze(&library, &bounded)?];
    let pin = library
        .cells
        .iter_mut()
        .find(|cell| cell.name == "DFFSR")
        .unwrap()
        .pins
        .iter_mut()
        .find(|pin| pin.name == "SN")
        .unwrap();
    assert_eq!(pin.timing.len(), 2);
    pin.timing.clear();
    assert_eq!(with[0], analyze(&library, &sdc)?);
    assert_eq!(with[1], analyze(&library, &bounded)?);
    Ok(())
}

#[test]
fn two_tri_state_drivers_are_refused_at_link_with_the_bus_bit() -> R<()> {
    let library = library()?;
    let design = netlist::parse(
        "module top (a, b, e1, e2, bus_out);
      input a, b, e1, e2;
      output [1:0] bus_out;
      TBUF left (.A(a), .EN(e1), .Y(bus_out[1]));
      TBUF right (.A(b), .EN(e2), .Y(bus_out[1]));
    endmodule",
    )?;
    let err = netlist::link(&design.modules[0], &library).unwrap_err();
    assert!(
        matches!(&err, LinkError::MultipleDrivers { net, .. } if net == "bus_out[1]"),
        "{err}"
    );
    Ok(())
}

/// The path to `ff/SN` does not use the generated clock, so declaring one
/// leaves the non-sequential check as OpenSTA 3.1.0 times it, with a primary
/// waveform that starts past its first period.
#[test]
fn a_generated_clock_leaves_a_late_primary_non_sequential_check_alone() -> R<()> {
    let library = library()?;
    let verilog = fs::read_to_string(file("set_reset.v"))?;
    let design = netlist::parse(&verilog)?;
    let netlist = netlist::link(design.module("set_reset").ok_or("missing top")?, &library)?;
    let late = fs::read_to_string(file("ideal.sdc"))?.replace("{4 44}", "{84 124}");
    assert!(late.contains("{84 124}"));
    let generated = format!(
        "{late}create_generated_clock -name g -source [get_ports ck] -divide_by 2 \
         [get_pins ff/Q]\n"
    );
    let checks = |text: &str| -> R<Vec<(f64, f64, f64)>> {
        let constraints = TimingConstraints::try_from(&sdc::parse(text, &netlist, &library)?)?;
        let timing = sta::analyze(&netlist, &constraints)?;
        Ok(timing
            .paths
            .iter()
            .filter(|path| path.endpoint == "ff/SN")
            .map(|path| (path.arrival, path.required, path.slack))
            .collect())
    };
    let alone = checks(&late)?;
    assert!(alone.contains(&(72.0, -4.0, -76.0)), "{alone:?}");
    assert_eq!(checks(&generated)?, alone);
    Ok(())
}
