//! The timing guidance of `chronos::pnr_guidance`: its golden files, the
//! slack and the load of every net against the oracle, the drive limits,
//! the criticality and the cell groups.
//!
//! The per-net comparison asks the oracle, for each pin, the worst path
//! through it under each analysis (`report_checks -through`) and, for each
//! net, its load (`report_net`); both are in
//! `tests/data/opensta/guidance/<fixture>.txt`, captured with
//!
//! ```text
//! OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_guidance -- <fixture> --raw
//! ```
//!
//! and produced again by a live run whenever `sta` is installed. A net's
//! slack is the least over its driver and its loads. The guidance states
//! the paths the analysis times; where the oracle has no path through a
//! net, the guidance states no slack for it.

use std::collections::BTreeMap;
use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse, Netlist, Terminal};
use chronos::pnr_guidance::{
    cell_groups, guidance, Guidance, GuidanceError, GuidanceOptions, Limit, LimitSource,
    LimitViolation,
};
use chronos::sdc;
use chronos::sta::{Analysis, AnalysisOptions, TimingConstraints};
use chronos_harness::design;
use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::guidance::{GuidanceReport, NetReport, ViolationKind};
use chronos_harness::opensta::OpenSta;
use chronos_harness::opensta::{parse_guidance, LimitKind, OracleGuidance, StaRun, Violator};
use chronos_harness::report::TimingReport;

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals a timing report prints, in ps and in fF.
const TOLERANCE: f64 = 1e-4;

/// How far the slack of a net on `rc_pipeline` may be from the oracle's
/// `lumped_cap` report, in ps. chronos delays every edge by the Elmore
/// delay of its wire and the oracle, with `lumped_cap`, delays none: the
/// wire delays along a path move its slack, and those of the clock net `ck`
/// move the capture edge of every check behind it. The largest difference
/// over the nets is 11.75 ps, on `ck`, `tap` and `n1`; the fixture's
/// `README.md` records the arrival times against the default calculator.
/// The loads agree to the tolerance of the lumped fixtures.
const RC_WIRE_TOLERANCE: f64 = 11.75 + TOLERANCE;

fn data_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/guidance")
}

fn captured(name: &str) -> R<OracleGuidance> {
    let text = std::fs::read_to_string(data_dir().join(format!("{name}.txt")))?;
    Ok(parse_guidance(&text)?)
}

fn golden(fixture: &Fixture) -> R<GuidanceReport> {
    let text = std::fs::read_to_string(fixture.dir().join("golden.guidance.json"))?;
    let report = GuidanceReport::from_json(&text)?;
    assert_eq!(report.design, fixture.top());
    Ok(report)
}

/// The guidance of `fixture`, rounded as the example rounds it.
fn fresh(fixture: &Fixture, options: &GuidanceOptions) -> R<GuidanceReport> {
    let library = design::library()?;
    let analysis = AnalysisOptions {
        slew_thresholds: library.slew_thresholds,
        ..AnalysisOptions::default()
    };
    let mut report =
        design::with_design(fixture, &library, fixture.sdc(), |netlist, constraints| {
            design::guidance(netlist, &library, fixture, &constraints, &analysis, options)
        })?;
    report.round();
    Ok(report)
}

#[test]
fn guidance_requires_net_loads_for_the_same_bits_in_order() -> R<()> {
    let library = design::library()?;
    let fixture = fixtures::by_name("inv_chain").unwrap();
    design::with_design(fixture, &library, fixture.sdc(), |netlist, constraints| {
        let mut timing = chronos::sta::analyze(netlist, &constraints)?;
        let options = GuidanceOptions::default();
        let check = |timing: &chronos::sta::TimingResult| {
            assert_eq!(
                guidance(netlist, &library, &constraints, timing, &options),
                Err(GuidanceError::NetLoadMismatch)
            );
        };
        timing.loads.swap(0, 1);
        check(&timing);
        timing.loads.swap(0, 1);
        let last = timing.loads.last_mut().unwrap();
        last.name.push_str("_other");
        check(&timing);
        timing.loads.pop();
        check(&timing);
        Ok(())
    })
}

#[test]
fn a_clockless_register_launch_keeps_slew_without_timing_its_clock_network() -> R<()> {
    let library = design::library()?;
    let fixture = fixtures::by_name("reg_to_reg").unwrap();
    let sdc = fixture.dir().join("exceptions/delay_no_clock.sdc");
    design::with_design(fixture, &library, sdc, |netlist, constraints| {
        let timing = chronos::sta::analyze(netlist, &constraints)?;
        let [path] = timing.paths.as_slice() else {
            panic!("expected one bounded data path");
        };
        let launch = &path.points[0];
        assert_eq!(launch.pin, "ff1/CK");
        assert_eq!(path.endpoint, "ff2/D");
        assert_eq!(launch.arrival, 0.0);
        assert!((launch.slew - 14.75).abs() <= TOLERANCE);
        assert!((path.slack + 25.5815).abs() <= TOLERANCE);
        for point in &path.points {
            let slack = timing
                .slacks
                .iter()
                .find(|slack| slack.pin == point.pin && slack.analysis == path.analysis)
                .unwrap_or_else(|| panic!("missing slack at {}", point.pin));
            assert!((slack.slack - path.slack).abs() <= TOLERANCE, "{slack:?}");
        }
        for pin in ["clk", "ckbuf1/A", "ckbuf1/Z", "ckbuf2/A", "ckbuf2/Z"] {
            assert!(timing.slacks.iter().all(|slack| slack.pin != pin), "{pin}");
        }
        let engine = guidance(
            netlist,
            &library,
            &constraints,
            &timing,
            &GuidanceOptions::default(),
        )?;
        let report = GuidanceReport::from_guidance(fixture.top(), &engine);
        let net = |name| report.nets.iter().find(|net| net.net_name == name).unwrap();
        assert_eq!(net("clk").worst_setup_slack_ps, None);
        assert!((net("clk1").worst_setup_slack_ps.unwrap() - path.slack).abs() <= TOLERANCE);
        Ok(())
    })
}

#[test]
fn a_propagated_clock_timed_at_an_output_reports_slack_on_every_net() -> R<()> {
    check_clock_output("set_propagated_clock [get_clocks ck]")
}

#[test]
fn an_ideal_clock_timed_at_an_output_reports_slack_on_every_net() -> R<()> {
    check_clock_output("")
}

fn check_clock_output(propagation_command: &str) -> R<()> {
    let library = design::library()?;
    let fixture = fixtures::by_name("inv_chain").unwrap();
    design::with_design(fixture, &library, fixture.sdc(), |netlist, _| {
        let sdc = format!(
            "\
            create_clock -name ck -period 100 [get_ports in1]\n\
            set_input_transition 20 [get_ports in1]\n\
            {propagation_command}\n\
            set_output_delay 5 -clock ck [get_ports out1]\n"
        );
        let constraints = TimingConstraints::try_from(&sdc::parse(&sdc, netlist, &library)?)?;
        let timing = chronos::sta::analyze(netlist, &constraints)?;
        assert_eq!(timing.paths.len(), 2);
        for path in &timing.paths {
            assert_eq!(path.endpoint, "out1");
            assert_eq!(path.points.len(), 10);
            for point in &path.points {
                let slack = timing
                    .slacks
                    .iter()
                    .find(|slack| slack.pin == point.pin && slack.analysis == path.analysis)
                    .unwrap_or_else(|| panic!("missing slack at {}", point.pin));
                assert!((slack.slack - path.slack).abs() <= TOLERANCE, "{slack:?}");
            }
        }
        let report = guidance(
            netlist,
            &library,
            &constraints,
            &timing,
            &GuidanceOptions::default(),
        )?;
        assert_eq!(report.nets.len(), 5);
        for net in &report.nets {
            assert!(
                (net.worst_setup_slack_ps.unwrap() + 51.64).abs() <= TOLERANCE,
                "{net:?}"
            );
            assert!(
                (net.worst_hold_slack_ps.unwrap() - 100.72).abs() <= TOLERANCE,
                "{net:?}"
            );
            assert_eq!(net.criticality, Some(1.0), "{net:?}");
        }
        Ok(())
    })
}

/// Query the external oracle on the same netlist and SDC as the in-process test.
fn live_guidance(
    top: &str,
    liberty: &Path,
    sdc: &str,
    pins: &[&str],
    nets: &[&str],
) -> R<Option<OracleGuidance>> {
    let verilog = data_dir().join(format!("{top}.v"));
    live_guidance_on(top, liberty, &verilog, sdc, pins, nets)
}

/// [`live_guidance`] on a netlist that need not be beside the captures.
fn live_guidance_on(
    top: &str,
    liberty: &Path,
    verilog: &Path,
    sdc: &str,
    pins: &[&str],
    nets: &[&str],
) -> R<Option<OracleGuidance>> {
    static NEXT_SDC: AtomicUsize = AtomicUsize::new(0);
    let Some(sta) = OpenSta::discover()? else {
        return Ok(None);
    };
    let (path, mut file) = loop {
        let id = NEXT_SDC.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("chronos-{top}-{}-{id}.sdc", std::process::id()));
        match std::fs::File::create_new(&path) {
            Ok(file) => break (path, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    };
    let run = StaRun::new(top)
        .liberty(liberty)
        .verilog(verilog)
        .sdc(&path)
        .digits(6);
    let out = (|| -> R<_> {
        file.write_all(sdc.as_bytes())?;
        drop(file);
        Ok(sta.guidance(&run, pins, nets)?)
    })();
    let removed = std::fs::remove_file(path);
    let out = out?;
    removed?;
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    Ok(Some(out.guidance))
}

const RECONVERGE_SDC: &str = "create_clock -name ck -period 100 [get_ports clk]\n\
    set_input_delay 10 -clock ck [get_ports din]\n\
    set_input_transition 50 [get_ports din]\n\
    set_input_transition 5 [get_ports clk]\n\
    set_output_delay 16 -clock ck [get_ports dout]\n";

#[test]
fn a_clock_used_as_data_shares_the_slew_at_reconvergence() -> R<()> {
    let library = design::library()?;
    let top = "clock_reconverge";
    let verilog = std::fs::read_to_string(data_dir().join(format!("{top}.v")))?;
    let design = parse(&verilog)?;
    let netlist = link(design.module(top).unwrap(), &library)?;
    let bound_from_din = "create_clock -name ck -period 100 [get_ports clk]\n\
        set_input_delay 35 -clock ck [get_ports din]\n\
        set_input_transition 5 [get_ports din]\n\
        set_input_transition 50 [get_ports clk]\n\
        set_max_delay 100 -from [get_ports din] -to [get_ports dout]\n";
    // din has no input delay: only the bound times it, and the clock still
    // sets the slew after the gate. OpenSTA 3.1.0 gives -2.000001 ps.
    let bound_only = "create_clock -name ck -period 100 [get_ports clk]\n\
        set_input_transition 50 [get_ports clk]\n\
        set_input_transition 5 [get_ports din]\n\
        set_max_delay 33 -from [get_ports din] -to [get_ports dout]\n";
    // In the first case din sets the slew used by the later clock arrival.
    // In the second the clock sets the slew on the bounded path from din.
    // OpenSTA 3.1.0 gives -0.999999 ps and +30 ps, respectively.
    for (sdc, start, arrival, required) in [
        (RECONVERGE_SDC, "clk", 85.0, 84.0),
        (bound_from_din, "din", 70.0, 100.0),
        (bound_only, "din", 35.0, 33.0),
    ] {
        for mode in ["", "set_propagated_clock [get_clocks ck]"] {
            let text = format!("{sdc}{mode}\n");
            let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
            let timing = chronos::sta::analyze(&netlist, &constraints)?;
            let setup = timing
                .paths
                .iter()
                .find(|p| p.analysis == Analysis::Max)
                .unwrap();
            assert_eq!(setup.startpoint, start);
            assert_eq!(setup.endpoint, "dout");
            let input = setup.points.iter().find(|p| p.pin == "b/A").unwrap();
            assert!((input.slew - 21.0).abs() <= TOLERANCE, "{mode}: {input:?}");
            assert!(
                (setup.arrival - arrival).abs() <= TOLERANCE,
                "{mode}: {setup:?}"
            );
            assert!((setup.required - required).abs() <= TOLERANCE);
            let report = guidance(
                &netlist,
                &library,
                &constraints,
                &timing,
                &GuidanceOptions::default(),
            )?;
            let expected = required - arrival;
            for name in [start, "n", "dout"] {
                let net = report.nets.iter().find(|net| net.net_name == name).unwrap();
                assert!(
                    (net.worst_setup_slack_ps.unwrap() - expected).abs() <= TOLERANCE,
                    "{net:?}"
                );
            }
            let pins = [start, "u/ZN", "b/A", "dout"];
            let oracle = live_guidance(top, &fixtures::cells(), &text, &pins, &[])?;
            if let Some(oracle) = &oracle {
                assert!((setup.slack - oracle.pins["dout"][1].unwrap()).abs() <= TOLERANCE);
            }
            for pin in pins {
                let slack = timing
                    .slacks
                    .iter()
                    .find(|s| s.pin == pin && s.analysis == Analysis::Max)
                    .unwrap();
                assert!(
                    (slack.slack - expected).abs() <= TOLERANCE,
                    "{mode}: {slack:?}"
                );
                if let Some(oracle) = &oracle {
                    assert!((slack.slack - oracle.pins[pin][1].unwrap()).abs() <= TOLERANCE);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn a_buffered_clock_contributes_slew_to_a_delay_bound_data_path() -> R<()> {
    let library = design::library()?;
    let top = "buffered_clock_reconverge";
    let verilog = std::fs::read_to_string(data_dir().join(format!("{top}.v")))?;
    let design = parse(&verilog)?;
    let netlist = link(design.module(top).unwrap(), &library)?;
    let base = "create_clock -name ck -period 100 [get_ports clk]\n\
        set_input_transition 5 [get_ports clk]\n\
        set_input_transition 5 [get_ports din]\n\
        set_max_delay 33 -from [get_ports din] -to [get_ports dout]\n\
        set_load 18 [get_nets ck1]\n";
    let pins = ["din", "u/ZN", "b/A", "dout"];
    let nets = ["din", "n", "dout"];
    for extra in [
        "",
        "set_input_delay 0 -clock ck [get_ports din]",
        "set_propagated_clock [get_clocks ck]",
    ] {
        let text = format!("{base}{extra}\n");
        let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
        let timing = chronos::sta::analyze(&netlist, &constraints)?;
        let setup = timing
            .paths
            .iter()
            .find(|p| p.analysis == Analysis::Max && p.endpoint == "dout")
            .unwrap();
        assert_eq!(setup.startpoint, "din");
        let input = setup.points.iter().find(|p| p.pin == "b/A").unwrap();
        assert!((input.slew - 15.2).abs() <= TOLERANCE, "{extra}: {input:?}");
        assert!((setup.required - 33.0).abs() <= TOLERANCE);
        let report = guidance(
            &netlist,
            &library,
            &constraints,
            &timing,
            &GuidanceOptions::default(),
        )?;
        for name in nets {
            let net = report.nets.iter().find(|net| net.net_name == name).unwrap();
            assert!(
                (net.worst_setup_slack_ps.unwrap() + 0.26).abs() <= TOLERANCE,
                "{extra}: {net:?}"
            );
        }
        let clock_net = report
            .nets
            .iter()
            .find(|net| net.net_name == "ck1")
            .unwrap();
        assert_eq!(clock_net.worst_setup_slack_ps, None);
        assert!((clock_net.worst_sink_slew_ps.unwrap() - 21.0).abs() <= TOLERANCE);
        if let Some(oracle) = live_guidance(top, &fixtures::cells(), &text, &pins, &nets)? {
            for pin in pins {
                let engine = timing
                    .slacks
                    .iter()
                    .find(|s| s.pin == pin && s.analysis == Analysis::Max)
                    .unwrap();
                assert!(
                    (engine.slack - oracle.pins[pin][1].unwrap()).abs() <= TOLERANCE,
                    "{extra}: {engine:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn a_register_keeps_its_clock_slew_at_data_reconvergence() -> R<()> {
    let library = design::library()?;
    let design = parse(
        "module top(input clk, input din, output dout, output q);
        wire n;
        NAND2 u (.A(clk), .B(din), .ZN(n));
        BUF b (.A(n), .Z(dout));
        DFF ff (.CK(n), .D(din), .Q(q));
        endmodule",
    )?;
    let netlist = link(design.module("top").unwrap(), &library)?;
    // The extra 1.5 fF on n adds 0.75 ps to both physical slews. The
    // register's propagated waveform comes from clk alone, while the
    // buffer's data delay uses the slower of clk and din.
    for (mode, clock_slew) in [
        ("set_clock_transition 5 [get_clocks ck]", 5.0),
        ("set_propagated_clock [get_clocks ck]", 12.75),
    ] {
        let constraints = TimingConstraints::try_from(&sdc::parse(
            &format!("{RECONVERGE_SDC}{mode}\n"),
            &netlist,
            &library,
        )?)?;
        let timing = chronos::sta::analyze(&netlist, &constraints)?;
        let setup = |pin| {
            timing
                .paths
                .iter()
                .find(|p| p.analysis == Analysis::Max && p.endpoint == pin)
                .unwrap()
        };
        let clock = setup("ff/D").capture_points.last().unwrap();
        assert_eq!(clock.pin, "ff/CK");
        assert!((clock.slew - clock_slew).abs() <= TOLERANCE, "{clock:?}");
        let data = setup("dout")
            .points
            .iter()
            .find(|p| p.pin == "b/A")
            .unwrap();
        assert!((data.slew - 21.75).abs() <= TOLERANCE, "{data:?}");
    }
    Ok(())
}

const INDEPENDENT_SDC: &str = "create_clock -name ck -period 100 [get_ports clk]\n\
    set_input_transition 20 [get_ports clk]\n\
    set_clock_transition 20 [get_clocks ck]\n\
    set_load 110 [get_nets trunk]\n\
    set_input_delay 2 -clock ck [get_ports din]\n\
    set_input_transition 10 [get_ports din]\n\
    set_output_delay 5 -clock ck [get_ports dout]\n";

#[test]
fn an_independent_delay_bound_preserves_electrical_guidance() -> R<()> {
    let top = "independent_bound";
    let liberty = data_dir().join("drive_limits.lib");
    let library = Library::from_ast(&parse_library(&std::fs::read_to_string(&liberty)?)?)?;
    let verilog = std::fs::read_to_string(data_dir().join(format!("{top}.v")))?;
    let design = parse(&verilog)?;
    let netlist = link(design.module(top).unwrap(), &library)?;
    let mut baseline = None;
    for (command, setup, hold) in [
        ("", None, None),
        ("set_max_delay 90 -from [get_ports din] -to [get_ports dout]", None, None),
        ("set_max_delay 90 -from [get_ports din]", None, None),
        ("set_min_delay 15 -through [get_pins d/Z]", None, None),
        ("set_max_delay 90 -from [get_ports din] -to [get_ports monitor]", None, None),
        // Both through pins are on this branch. Only their order changes.
        ("set_max_delay 90 -from [get_clocks ck] -through [get_pins u2/A] -through [get_pins u1/ZN] -to [get_ports monitor]", None, None),
        ("set_max_delay 90 -from [get_clocks ck] -through [get_pins u1/ZN] -through [get_pins u2/A] -to [get_ports monitor]", Some(-65.500008), None),
        // u1 inverts the clock before it reaches the through pin.
        ("set_min_delay 40 -rise_from [get_ports clk] -rise_through [get_pins u1/ZN] -rise_to [get_ports monitor]", None, None),
        ("set_min_delay 40 -rise_from [get_ports clk] -fall_through [get_pins u1/ZN] -rise_to [get_ports monitor]", None, Some(114.899994)),
    ] {
        let text = format!("{INDEPENDENT_SDC}{command}\n");
        let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
        let timing = chronos::sta::analyze(&netlist, &constraints)?;
        let report = guidance(&netlist, &library, &constraints, &timing, &GuidanceOptions::default())?;
        let trunk = report.nets.iter().find(|net| net.net_name == "trunk").unwrap();
        let check = |actual: Option<f64>, expected: Option<f64>| match (actual, expected) {
            (Some(a), Some(b)) => assert!((a - b).abs() <= TOLERANCE, "{command}: {a} vs {b}"),
            _ => assert_eq!(actual, expected, "{command}"),
        };
        check(trunk.worst_setup_slack_ps, setup);
        check(trunk.worst_hold_slack_ps, hold);
        assert_eq!(trunk.total_load_ff, 114.0);
        let untimed = setup.is_none() && hold.is_none();
        if untimed {
            assert_eq!(trunk.worst_sink_slew_ps, Some(20.0), "{command}");
            assert!(report.violations.iter().all(|v| v.kind != Limit::MaxTransition));
            let electrical = (timing.slews, report.violations);
            assert_eq!(&electrical, baseline.get_or_insert_with(|| electrical.clone()), "{command}");
        }
        if let Some(oracle) = live_guidance(top, &liberty, &text, &["u1/ZN"], &["trunk"])? {
            assert!((oracle.nets["trunk"].total_capacitance_ff - trunk.total_load_ff).abs() <= TOLERANCE);
            let [min, max] = oracle.pins.get("u1/ZN").copied().unwrap_or_default();
            check(trunk.worst_setup_slack_ps, max);
            check(trunk.worst_hold_slack_ps, min);
            if untimed {
                assert!(oracle.violations.iter().all(|v| v.kind != LimitKind::MaxSlew));
            }
        }
    }
    Ok(())
}

#[test]
fn a_delay_bound_keeps_the_violations_of_an_unconstrained_branch() -> R<()> {
    let top = "independent_bound";
    let liberty = data_dir().join("drive_limits.lib");
    let library = Library::from_ast(&parse_library(&std::fs::read_to_string(&liberty)?)?)?;
    let verilog = std::fs::read_to_string(data_dir().join(format!("{top}.v")))?;
    let design = parse(&verilog)?;
    let netlist = link(design.module(top).unwrap(), &library)?;
    let base = "create_clock -name ck -period 100\n\
        set_load 110 [get_nets trunk]\n\
        set_input_delay 2 -clock ck [get_ports din]\n\
        set_input_transition 10 [get_ports din]\n\
        set_output_delay 5 -clock ck [get_ports dout]\n";
    let mut baseline = None;
    for command in [
        "",
        "set_max_delay 90 -from [get_ports din] -to [get_ports dout]",
    ] {
        let text = format!("{base}{command}\n");
        let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
        let timing = chronos::sta::analyze(&netlist, &constraints)?;
        let report = guidance(
            &netlist,
            &library,
            &constraints,
            &timing,
            &GuidanceOptions::default(),
        )?;
        let trunk = report
            .nets
            .iter()
            .find(|net| net.net_name == "trunk")
            .unwrap();
        assert!((trunk.worst_sink_slew_ps.unwrap() - 67.0).abs() <= TOLERANCE);
        assert_eq!(trunk.worst_setup_slack_ps, None);
        assert_eq!(report.summary.electrical_violation_count, 2);
        let electrical = (timing.slews, report.violations);
        assert_eq!(
            &electrical,
            baseline.get_or_insert_with(|| electrical.clone()),
            "{command}"
        );
        if let Some(oracle) = live_guidance(top, &liberty, &text, &["u1/ZN"], &["trunk"])? {
            assert_eq!(oracle.violations.len(), 2, "{:?}", oracle.violations);
        }
    }
    Ok(())
}

#[test]
fn a_faster_virtual_clock_changes_criticality_at_fixed_slack() -> R<()> {
    let library = design::library()?;
    let design = parse("module top(input din, output dout); BUF b (.A(din), .Z(dout)); endmodule")?;
    let netlist = link(design.module("top").unwrap(), &library)?;
    for (extra_clock, period, criticality) in [
        ("", 100.0, 0.615),
        ("create_clock -name fast -period 50", 50.0, 0.23),
    ] {
        let text = format!(
            "create_clock -name slow -period 100\n\
            set_input_delay 30 -clock slow [get_ports din]\n\
            set_input_transition 5 [get_ports din]\n\
            set_output_delay 16 -clock slow [get_ports dout]\n{extra_clock}\n"
        );
        let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
        let timing = chronos::sta::analyze(&netlist, &constraints)?;
        let report = guidance(
            &netlist,
            &library,
            &constraints,
            &timing,
            &GuidanceOptions::default(),
        )?;
        assert_eq!(report.summary.reference_slack_ps, Some(period));
        assert_eq!(report.nets.len(), 2);
        for net in &report.nets {
            assert!(
                (net.worst_setup_slack_ps.unwrap() - 38.5).abs() <= TOLERANCE,
                "{net:?}"
            );
            assert!(
                (net.criticality.unwrap() - criticality).abs() <= TOLERANCE,
                "{net:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_untimed_sink_still_reports_its_slew_limit() -> R<()> {
    let library = design::library()?;
    let fixture = fixtures::by_name("inv_chain").unwrap();
    design::with_design(fixture, &library, fixture.sdc(), |netlist, _| {
        let constraints = TimingConstraints::try_from(&sdc::parse("", netlist, &library)?)?;
        let report = design::guidance(
            netlist,
            &library,
            fixture,
            &constraints,
            &AnalysisOptions::default(),
            &GuidanceOptions::default(),
        )?;
        let input = report
            .nets
            .iter()
            .find(|net| net.net_name == "in1")
            .unwrap();
        assert_eq!(input.max_slew_limit_ps, Some(100.0));
        // Delay calculation reaches a port that no constraint times.
        assert_eq!(input.worst_sink_slew_ps, Some(0.0));
        assert_eq!(input.slew_slack_ps, Some(100.0));
        Ok(())
    })
}

/// For each net bit, the names of its driver and its loads, by net name.
fn pins_of(netlist: &Netlist<'_>) -> BTreeMap<String, Vec<String>> {
    netlist
        .nets
        .iter()
        .map(|bit| {
            let names = bit
                .driver
                .iter()
                .chain(&bit.loads)
                .map(|terminal| match terminal {
                    Terminal::Port(_) => bit.name.clone(),
                    terminal => netlist.report_name(*terminal),
                })
                .collect();
            (bit.name.clone(), names)
        })
        .collect()
}

/// The names of the nets of `netlist`.
fn nets_of(netlist: &Netlist<'_>) -> Vec<String> {
    netlist.nets.iter().map(|bit| bit.name.clone()).collect()
}

/// Checks every net of `report` against the oracle's `pins` and `nets`, by
/// the pin names of `pins_of`, and returns how many nets stated a slack.
fn check_nets(
    report: &GuidanceReport,
    oracle: &OracleGuidance,
    pins: &BTreeMap<String, Vec<String>>,
    slack_tolerance: f64,
    what: &impl Fn() -> String,
) -> usize {
    let mut stated = 0;
    for net in &report.nets {
        let what = || format!("{}: net {}", what(), net.net_name);
        let load = oracle
            .nets
            .get(&net.net_name)
            .unwrap_or_else(|| panic!("{}: the oracle states no load", what()));
        assert!(
            (net.total_load_ff - load.total_capacitance_ff).abs() <= TOLERANCE,
            "{}: load {} against the oracle's {}",
            what(),
            net.total_load_ff,
            load.total_capacitance_ff
        );
        assert_eq!(net.sink_count, load.loads, "{}: loads", what());
        let worst = |analysis: usize| {
            pins[&net.net_name]
                .iter()
                .filter_map(|pin| oracle.pins.get(pin).and_then(|at| at[analysis]))
                .fold(None, |worst: Option<f64>, slack| {
                    Some(worst.map_or(slack, |kept| kept.min(slack)))
                })
        };
        let (setup, hold) = (worst(1), worst(0));
        let check = |ours: Option<f64>, theirs: Option<f64>, analysis: &str| match (ours, theirs) {
            (Some(ours), Some(theirs)) => {
                assert!(
                    (ours - theirs).abs() <= slack_tolerance,
                    "{}: {analysis} slack {ours} against the oracle's {theirs}, \
                     {} apart with a tolerance of {slack_tolerance}",
                    what(),
                    (ours - theirs).abs()
                );
            }
            (None, None) => {}
            (ours, theirs) => panic!(
                "{}: {analysis} slack {ours:?} against the oracle's {theirs:?}",
                what()
            ),
        };
        check(net.worst_setup_slack_ps, setup, "setup");
        check(net.worst_hold_slack_ps, hold, "hold");
        stated +=
            usize::from(net.worst_setup_slack_ps.is_some() || net.worst_hold_slack_ps.is_some());
    }
    stated
}

/// The pins of the nets and the nets of `fixture`, for the oracle's queries.
fn oracle_objects(netlist: &Netlist<'_>) -> (Vec<String>, Vec<String>) {
    let pins = netlist
        .instances
        .iter()
        .enumerate()
        .flat_map(|(instance, cell)| {
            cell.pins
                .iter()
                .enumerate()
                .filter_map(move |(pin, connection)| {
                    connection
                        .net
                        .map(|_| netlist.report_name(Terminal::Pin { instance, pin }))
                })
        })
        .chain(
            netlist
                .nets
                .iter()
                .filter(|bit| bit.port.is_some())
                .map(|bit| bit.name.clone()),
        )
        .collect();
    (pins, nets_of(netlist))
}

#[test]
fn the_golden_guidance_files_match_fresh_runs_byte_for_byte() -> R<()> {
    for fixture in fixtures::ALL {
        let text = std::fs::read_to_string(fixture.dir().join("golden.guidance.json"))?;
        let report = fresh(fixture, &GuidanceOptions::default())?;
        // The example prints the JSON with a final new line.
        assert_eq!(format!("{}\n", report.to_json()?), text, "{}", fixture.name);
        assert_eq!(
            fresh(fixture, &GuidanceOptions::default())?.to_json()?,
            report.to_json()?
        );
        assert_eq!(&golden(fixture)?, &report, "{}", fixture.name);
        // A second run gives the same bytes again.
    }
    Ok(())
}

#[test]
fn every_net_matches_the_captured_oracle_guidance() -> R<()> {
    let mut off_the_worst_paths_count = 0;
    for fixture in fixtures::lumped() {
        let library = design::library()?;
        let report = fresh(fixture, &GuidanceOptions::default())?;
        let oracle = captured(fixture.name)?;
        let (stated, off) = design::with_design(fixture, &library, fixture.sdc(), |netlist, _| {
            let stated = check_nets(&report, &oracle, &pins_of(netlist), TOLERANCE, &|| {
                fixture.name.to_owned()
            });
            Ok((stated, off_the_worst_paths(fixture, netlist, &report)?))
        })?;
        assert!(stated > 0, "{}", fixture.name);
        off_the_worst_paths_count += off;
    }
    // The least slack through a pin is what a timing report never states
    // for a net on no worst path.
    assert!(
        off_the_worst_paths_count > 0,
        "no net off the worst paths was compared"
    );
    Ok(())
}

/// How many nets of `fixture` are on no reported worst path and still state
/// a slack, checked against the numbers the oracle states for them.
fn off_the_worst_paths(
    fixture: &Fixture,
    netlist: &Netlist<'_>,
    report: &GuidanceReport,
) -> R<usize> {
    let timing: TimingReport =
        TimingReport::from_json(&std::fs::read_to_string(fixture.golden())?)?;
    let on_a_worst_path: std::collections::BTreeSet<String> = timing
        .paths
        .iter()
        .flat_map(|path| path.points.iter().map(|point| point.pin.clone()))
        .collect();
    let mut count = 0;
    for (name, pins) in pins_of(netlist) {
        let off = pins.iter().all(|pin| !on_a_worst_path.contains(pin));
        let net = &report.nets.iter().find(|net| net.net_name == name).unwrap();
        if off && (net.worst_setup_slack_ps.is_some() || net.worst_hold_slack_ps.is_some()) {
            count += 1;
        }
    }
    Ok(count)
}

#[test]
fn rc_pipeline_names_its_wire_model_and_states_its_tolerance() -> R<()> {
    // The oracle times `rc_pipeline` with its `lumped_cap` delay calculator,
    // where a wire loads its driver and delays nothing; chronos uses its
    // default Elmore wire model, where a wire also delays each edge.
    let fixture = &fixtures::RC_PIPELINE;
    let library = design::library()?;
    let report = fresh(fixture, &GuidanceOptions::default())?;
    let oracle = captured("rc_pipeline.lumped_cap")?;
    let text = std::fs::read_to_string(data_dir().join("rc_pipeline.lumped_cap.txt"))?;
    assert!(
        text.contains(&format!(
            "{}\tlumped_cap",
            chronos_harness::opensta::DELAY_CALCULATOR_LINE
        )),
        "the capture names its delay calculator"
    );
    let stated = design::with_design(fixture, &library, fixture.sdc(), |netlist, _| {
        Ok(check_nets(
            &report,
            &oracle,
            &pins_of(netlist),
            RC_WIRE_TOLERANCE,
            &|| "rc_pipeline".to_owned(),
        ))
    })?;
    assert!(stated > 0);
    Ok(())
}

#[test]
fn sdc_drive_limits_match_the_captured_checks_and_preserve_timing() -> R<()> {
    let dir = data_dir();
    let lib_path = dir.join("drive_limits.lib");
    let source = std::fs::read_to_string(&lib_path)?;
    let library = Library::from_ast(&parse_library(&source)?)?;
    let verilog = std::fs::read_to_string(dir.join("drive_limits.v"))?;
    let design = parse(&verilog)?;
    let netlist = link(&design.modules[0], &library)?;
    let base = std::fs::read_to_string(dir.join("drive_limits.sdc"))?;
    let parse_constraints = |text: &str| -> R<TimingConstraints> {
        Ok(TimingConstraints::try_from(&sdc::parse(
            text, &netlist, &library,
        )?)?)
    };
    let baseline = chronos::sta::analyze(&netlist, &parse_constraints(&base)?)?;
    for case in ["tight", "loose", "ports", "overlap"] {
        let fragment = std::fs::read_to_string(dir.join(format!("limits/{case}.sdc")))?;
        let text = format!("{base}\n{fragment}");
        let constraints = parse_constraints(&text)?;
        let timing = chronos::sta::analyze(&netlist, &constraints)?;
        assert_eq!(timing, baseline, "{case}");
        let engine = guidance(
            &netlist,
            &library,
            &constraints,
            &timing,
            &GuidanceOptions::default(),
        )?;
        if case == "overlap" {
            let net = |name| engine.nets.iter().find(|n| n.net_name == name).unwrap();
            let input = net("in1");
            assert_eq!((input.fanout_load, input.sink_count), (5.0, 1));
            assert_eq!(
                (input.max_fanout_limit, input.fanout_limit_source),
                (Some(2.0), Some(LimitSource::SdcDesign))
            );
            assert_eq!(
                (input.max_cap_limit_ff, input.cap_limit_source),
                (Some(0.125), Some(LimitSource::SdcPort))
            );
            assert_eq!(
                (input.driver_slew_limit_ps, input.driver_slew_limit_source),
                (Some(11.0), Some(LimitSource::SdcPort))
            );
            assert_eq!(net("out1").max_slew_limit_ps, Some(25.0));
            assert_eq!(net("out1").slew_limit_source, Some(LimitSource::SdcDesign));
        }
        let oracle = captured(&format!("limits/{case}"))?;
        if let Some(live) = live_guidance(
            "drive_limits",
            &dir.join("drive_limits.lib"),
            &text,
            &[],
            &[],
        )? {
            assert_eq!(live.violations.len(), oracle.violations.len(), "{case}");
            check_violations(&engine, &live.violations);
        }
        let extra = check_violations(&engine, &oracle.violations);
        if matches!(case, "loose" | "ports") {
            assert_eq!(extra.len(), 1, "{case}: {extra:?}");
            assert_eq!(
                (&*extra[0].pin, extra[0].kind),
                ("ff1/Q", Limit::MaxCapacitance)
            );
        } else {
            assert!(extra.is_empty(), "{case}: {extra:?}");
        }
    }
    Ok(())
}

/// The `drive_limits` sources, edited in memory, and their guidance. The live
/// oracle reads the same edited sources.
fn edited_drive_limits(
    library_source: &str,
    verilog: &str,
    sdc: &str,
) -> R<(Guidance, Option<Vec<Violator>>)> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let library = Library::from_ast(&parse_library(library_source)?)?;
    let design = parse(verilog)?;
    let netlist = link(&design.modules[0], &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(sdc, &netlist, &library)?)?;
    let timing = chronos::sta::analyze(&netlist, &constraints)?;
    let engine = guidance(
        &netlist,
        &library,
        &constraints,
        &timing,
        &GuidanceOptions::default(),
    )?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let stem = format!("chronos-edited-{}-{id}", std::process::id());
    let lib_path = std::env::temp_dir().join(format!("{stem}.lib"));
    let verilog_path = std::env::temp_dir().join(format!("{stem}.v"));
    std::fs::write(&lib_path, library_source)?;
    std::fs::write(&verilog_path, verilog)?;
    let live = live_guidance_on("drive_limits", &lib_path, &verilog_path, sdc, &[], &[]);
    std::fs::remove_file(lib_path)?;
    std::fs::remove_file(verilog_path)?;
    Ok((engine, live?.map(|oracle| oracle.violations)))
}

/// The pins that break `kind`, in the order of the violations.
fn violating(engine: &Guidance, kind: Limit) -> Vec<&str> {
    engine
        .violations
        .iter()
        .filter(|violation| violation.kind == kind)
        .map(|violation| violation.pin.as_str())
        .collect()
}

#[test]
fn a_bidirectional_driver_takes_the_default_fanout_limit() -> R<()> {
    let dir = data_dir();
    let source = std::fs::read_to_string(dir.join("drive_limits.lib"))?;
    // INV1/ZN becomes bidirectional and loses its own fanout limit.
    let (before, inv1) = source.split_once("cell ( INV1 )").ok_or("no INV1")?;
    let inv1 = inv1
        .replacen(
            "pin ( ZN ) {\n      direction : \"output\";",
            "pin ( ZN ) {\n      direction : \"inout\";",
            1,
        )
        .replacen("      max_fanout : 2.0;\n", "", 1);
    let source = format!("{before}cell ( INV1 ){inv1}")
        .replace("default_max_fanout : 8.0", "default_max_fanout : 1.0");
    let verilog = std::fs::read_to_string(dir.join("drive_limits.v"))?;
    let sdc = std::fs::read_to_string(dir.join("drive_limits.sdc"))?;
    let (engine, live) = edited_drive_limits(&source, &verilog, &sdc)?;
    let n1 = engine.nets.iter().find(|net| net.net_name == "n1").unwrap();
    assert_eq!(
        (n1.max_fanout_limit, n1.fanout_limit_source, n1.fanout_slack),
        (Some(1.0), Some(LimitSource::LibertyDefault), Some(-8.0))
    );
    assert_eq!(violating(&engine, Limit::MaxFanout), ["u1/ZN", "u2/ZN"]);
    for oracle in [Some(captured("limits/inout")?.violations), live]
        .into_iter()
        .flatten()
    {
        // The library's transition default still applies to outputs alone
        // in chronos; OpenSTA also applies it to a bidirectional driver.
        let (inout_slew, shared): (Vec<_>, Vec<_>) = oracle
            .into_iter()
            .partition(|row| row.pin == "u1/ZN" && row.kind == LimitKind::MaxSlew);
        assert_eq!(inout_slew.len(), 1);
        check_violations(&engine, &shared);
        assert_eq!(
            shared
                .iter()
                .filter(|row| row.kind == LimitKind::MaxFanout)
                .count(),
            2
        );
    }
    assert!(!violating(&engine, Limit::MaxTransition).contains(&"u1/ZN"));
    Ok(())
}

#[test]
fn fractional_fanout_at_the_limit_is_not_a_violation() -> R<()> {
    let dir = data_dir();
    let source = std::fs::read_to_string(dir.join("drive_limits.lib"))?
        .replace("fanout_load : 2.0;", "fanout_load : 0.1;")
        .replace("fanout_load : 4.0;", "fanout_load : 0.2;");
    let verilog =
        std::fs::read_to_string(dir.join("drive_limits.v"))?.replace("INV2 u3", "INV4 u3");
    let base = std::fs::read_to_string(dir.join("drive_limits.sdc"))?;
    for (limit, violated) in [(0.3, false), (0.29, true)] {
        let sdc = format!("{base}\nset_max_fanout {limit} [current_design]\n");
        let (engine, live) = edited_drive_limits(&source, &verilog, &sdc)?;
        let n1 = engine.nets.iter().find(|net| net.net_name == "n1").unwrap();
        assert_eq!(
            violating(&engine, Limit::MaxFanout).contains(&"u1/ZN"),
            violated,
            "{limit}"
        );
        if violated {
            assert!((n1.fanout_slack.unwrap() + 0.01).abs() <= TOLERANCE);
        } else {
            assert_eq!((n1.fanout_load, n1.fanout_slack), (0.3, Some(0.0)));
        }
        if let Some(live) = live {
            let flagged = live
                .iter()
                .any(|row| row.pin == "u1/ZN" && row.kind == LimitKind::MaxFanout);
            assert_eq!(flagged, violated, "{limit}: {live:?}");
        }
    }
    Ok(())
}

#[test]
fn signed_zero_limits_tie_on_their_source() -> R<()> {
    let dir = data_dir();
    let source = std::fs::read_to_string(dir.join("drive_limits.lib"))?;
    let verilog = std::fs::read_to_string(dir.join("drive_limits.v"))?;
    let mut sdc = std::fs::read_to_string(dir.join("drive_limits.sdc"))?;
    sdc.push_str("\nset_max_fanout -0 [current_design]\nset_max_fanout 0 [get_ports in1]\n");
    let (engine, _) = edited_drive_limits(&source, &verilog, &sdc)?;
    let input = engine
        .nets
        .iter()
        .find(|net| net.net_name == "in1")
        .unwrap();
    assert_eq!(input.fanout_limit_source, Some(LimitSource::SdcPort));
    Ok(())
}

/// chronos checks the load and fanout of a driver whatever case analysis
/// says, and a transition only where it times one. OpenSTA 3.1.0 skips the
/// load and fanout of a constant driver, and reports a transition at u1/A.
#[test]
fn case_analysis_differs_from_the_oracle_only_at_constant_terminals() -> R<()> {
    let dir = data_dir();
    let source = std::fs::read_to_string(dir.join("drive_limits.lib"))?;
    let verilog = std::fs::read_to_string(dir.join("drive_limits.v"))?;
    let base = std::fs::read_to_string(dir.join("drive_limits.sdc"))?;
    let fragment = std::fs::read_to_string(dir.join("limits/case.sdc"))?;
    let (engine, live) = edited_drive_limits(&source, &verilog, &format!("{base}\n{fragment}"))?;
    let constant = ["in1", "u1/ZN", "u2/ZN"];
    assert_eq!(violating(&engine, Limit::MaxFanout), constant);
    for oracle in [Some(captured("limits/case")?.violations), live]
        .into_iter()
        .flatten()
    {
        let (untimed, shared): (Vec<_>, Vec<_>) = oracle
            .into_iter()
            .partition(|row| row.pin == "u1/A" && row.kind == LimitKind::MaxSlew);
        assert_eq!(untimed.len(), 1);
        let extra: Vec<_> = check_violations(&engine, &shared)
            .iter()
            .map(|violation| (violation.pin.as_str(), violation.kind))
            .collect();
        let expected: Vec<_> = constant
            .iter()
            .flat_map(|&pin| [(pin, Limit::MaxCapacitance), (pin, Limit::MaxFanout)])
            .collect();
        assert_eq!(extra, expected);
    }
    Ok(())
}

/// The `drive_limits` design and its guidance under `options`.
fn drive_limits(
    options: &GuidanceOptions,
) -> R<(GuidanceReport, Guidance, BTreeMap<String, Vec<String>>)> {
    let library_source = std::fs::read_to_string(data_dir().join("drive_limits.lib"))?;
    let library = Library::from_ast(&parse_library(&library_source)?)?;
    let verilog = std::fs::read_to_string(data_dir().join("drive_limits.v"))?;
    let sdc = std::fs::read_to_string(data_dir().join("drive_limits.sdc"))?;
    let design = parse(&verilog)?;
    let module = design.module("drive_limits").ok_or("no module")?;
    let netlist = link(module, &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&sdc, &netlist, &library)?)?;
    let result = chronos::sta::analyze(&netlist, &constraints)?;
    let engine = guidance(&netlist, &library, &constraints, &result, options)?;
    let mut report = GuidanceReport::from_guidance(&netlist.module, &engine);
    report.round();
    Ok((report, engine, pins_of(&netlist)))
}

#[test]
fn the_drive_limits_match_the_oracle_where_it_checks() -> R<()> {
    let (report, engine, pins) = drive_limits(&GuidanceOptions::default())?;
    let oracle = captured("drive_limits")?;
    let stated = check_nets(&report, &oracle, &pins, TOLERANCE, &|| {
        "drive_limits".to_owned()
    });
    assert!(stated >= 5);

    // The oracle reports INV1's pins: u1/A against its own transition limit,
    // u1/ZN against the library's transition default and its own capacitance
    // and fanout limits.
    let expected = [
        Violator {
            pin: "u1/A".to_owned(),
            kind: LimitKind::MaxSlew,
            limit: 60.0,
            value: 80.0,
            slack: -20.0,
        },
        Violator {
            pin: "u1/ZN".to_owned(),
            kind: LimitKind::MaxSlew,
            limit: 60.0,
            value: 80.0,
            slack: -20.0,
        },
        Violator {
            pin: "u1/ZN".to_owned(),
            kind: LimitKind::MaxFanout,
            limit: 2.0,
            value: 4.0,
            slack: -2.0,
        },
        Violator {
            pin: "u1/ZN".to_owned(),
            kind: LimitKind::MaxCapacitance,
            limit: 20.0,
            value: 108.0,
            slack: -88.0,
        },
    ];
    assert_eq!(oracle.violations.len(), expected.len());
    for (theirs, ours) in oracle.violations.iter().zip(&expected) {
        assert_eq!((&theirs.pin, theirs.kind), (&ours.pin, ours.kind));
        for (a, b) in [
            (theirs.limit, ours.limit),
            (theirs.value, ours.value),
            (theirs.slack, ours.slack),
        ] {
            assert!((a - b).abs() <= TOLERANCE, "{theirs:?}");
        }
    }

    // OpenSTA 3.1.0 omits the default capacitance limit on the flop output.
    let extra = check_violations(&engine, &oracle.violations);
    let [extra] = extra.as_slice() else {
        panic!("unexpected additional violations: {extra:?}");
    };
    assert_eq!(
        (
            extra.pin.as_str(),
            ViolationKind::from(extra.kind),
            extra.limit,
            extra.value,
            extra.slack
        ),
        ("ff1/Q", ViolationKind::MaxCapacitance, 40.0, 50.0, -10.0)
    );
    assert_eq!(report.summary.electrical_violation_count, 5);
    assert_eq!(extra.source, LimitSource::LibertyDefault);
    let fanout = report
        .violations
        .iter()
        .find(|v| v.kind == ViolationKind::MaxFanout)
        .unwrap();
    assert_eq!(fanout.source, Some(LimitSource::LibertyPin));

    // The net driven through the broken limit: 108 fF against 20.
    let n1 = &report.nets.iter().find(|net| net.net_name == "n1").unwrap();
    assert_eq!(
        (n1.total_load_ff, n1.max_cap_limit_ff, n1.cap_slack_ff),
        (108.0, Some(20.0), Some(-88.0))
    );
    // Both sinks are INV2/A inputs with no explicit transition limit.
    assert_eq!(
        (
            n1.worst_sink_slew_ps,
            n1.max_slew_limit_ps,
            n1.slew_slack_ps
        ),
        (Some(80.0), None, None)
    );
    // The dead-end net n3 has a load and no timed path: no slack.
    let n3 = &report.nets.iter().find(|net| net.net_name == "n3").unwrap();
    assert_eq!((n3.sink_count, n3.total_load_ff), (0, 0.0));
    assert_eq!(
        (
            n3.worst_setup_slack_ps,
            n3.worst_hold_slack_ps,
            n3.criticality
        ),
        (None, None, None)
    );
    // u3/ZN states no capacitance limit: the library's default holds for it.
    assert_eq!(
        (n3.max_cap_limit_ff, n3.cap_slack_ff),
        (Some(40.0), Some(40.0))
    );
    Ok(())
}

#[test]
fn violation_kinds_round_trip_under_their_liberty_names() -> R<()> {
    for (kind, name, old_name) in [
        (
            ViolationKind::MaxCapacitance,
            "max_capacitance",
            "maxcapacitance",
        ),
        (
            ViolationKind::MaxTransition,
            "max_transition",
            "maxtransition",
        ),
    ] {
        let encoded = serde_json::to_value(kind)?;
        assert_eq!(encoded, name);
        assert_eq!(serde_json::from_value::<ViolationKind>(encoded)?, kind);
        assert_eq!(
            serde_json::from_value::<ViolationKind>(old_name.into())?,
            kind
        );
    }
    Ok(())
}

#[test]
fn cells_with_other_supplies_are_not_interchangeable() -> R<()> {
    let buffer = |name: &str, supplies: &[(&str, &str)], input: &str, output: &str| {
        let pg: String = supplies
            .iter()
            .map(|(pin, kind)| format!("pg_pin ({pin}) {{ pg_type : {kind}; }}\n"))
            .collect();
        format!(
            "cell ({name}) {{ {pg} \
             pin (A) {{ direction : input; related_power_pin : {input}; }} \
             pin (Z) {{ direction : output; function : \"A\"; related_power_pin : {output}; }} }}\n"
        )
    };
    let power = "primary_power";
    let ground = "primary_ground";
    let one = [("VDD", power), ("VSS", ground)];
    let two = [("VDDA", power), ("VDDB", power), ("VSS", ground)];
    let source = format!(
        "library (l) {{ time_unit : \"1ps\"; capacitive_load_unit (1, ff); \
         voltage_unit : \"1V\"; current_unit : \"1mA\"; pulling_resistance_unit (1, kohm); \
         leakage_power_unit : \"1nW\";\n{}{}{}{} }}",
        buffer("B1", &one, "VDD", "VDD"),
        buffer("B2", &one, "VDD", "VDD"),
        buffer("SHIFT", &two, "VDDA", "VDDB"),
        buffer("OTHER", &two, "VDDB", "VDDA"),
    );
    let library = Library::from_ast(&parse_library(&source)?)?;
    let groups: Vec<Vec<String>> = cell_groups(&library)
        .into_iter()
        .map(|group| group.cells.into_iter().map(|cell| cell.name).collect())
        .collect();
    assert_eq!(groups, [["B1", "B2"]]);
    let buffers: Vec<String> = chronos::pnr_guidance::buffer_cells(&library)
        .into_iter()
        .map(|cell| cell.name)
        .collect();
    assert_eq!(buffers, ["B1", "B2"]);
    Ok(())
}

#[test]
fn the_cells_group_by_equivalence_and_order_by_drive() -> R<()> {
    let library_source = std::fs::read_to_string(data_dir().join("drive_limits.lib"))?;
    let library = Library::from_ast(&parse_library(&library_source)?)?;
    let groups = cell_groups(&library);
    let names: Vec<Vec<&str>> = groups
        .iter()
        .map(|group| group.cells.iter().map(|cell| cell.name.as_str()).collect())
        .collect();
    let expected: Vec<Vec<&str>> = vec![
        vec!["INV1", "INV2", "INV4"],
        vec!["BUF1", "BUF2"],
        vec!["DFF1", "DFF2"],
    ];
    assert_eq!(names, expected);
    // The drive resistance is the smaller load coefficient of an output,
    // ps/fF: the falling edge for an inverter.
    let drives: Vec<Vec<Option<f64>>> = groups
        .iter()
        .map(|group| {
            group
                .cells
                .iter()
                .map(|cell| cell.drive_ps_per_ff)
                .collect()
        })
        .collect();
    let expected: Vec<Vec<Option<f64>>> = vec![
        vec![Some(0.75), Some(0.325), Some(0.1625)],
        vec![Some(0.6), Some(0.3)],
        vec![Some(0.3), Some(0.065)],
    ];
    for (drives, expected) in drives.iter().flatten().zip(expected.iter().flatten()) {
        assert!(
            (drives.unwrap() - expected.unwrap()).abs() < 1e-12,
            "{drives:?}"
        );
    }
    // NAND2, INVODD and BUFODD differ in a pin; DFFN clocks on the other
    // edge. None stands in for another cell.
    let grouped: std::collections::BTreeSet<&str> = names.iter().flatten().copied().collect();
    for alone in ["NAND2", "INVODD", "BUFODD", "DFFN"] {
        assert!(!grouped.contains(alone), "{alone}");
    }
    assert_eq!(groups[0].cells[0].footprint.as_deref(), Some("inv"));
    // The groups are asked for, and only then.
    assert!(drive_limits(&GuidanceOptions::default())?
        .0
        .cell_groups
        .is_empty());
    let with = drive_limits(&GuidanceOptions {
        cell_groups: true,
        ..GuidanceOptions::default()
    })?;
    assert_eq!(with.0.cell_groups.len(), 3);
    let buffers: Vec<_> = with
        .0
        .buffer_cells
        .iter()
        .map(|cell| cell.name.as_str())
        .collect();
    assert_eq!(buffers, ["BUF1", "BUFODD", "BUF2"]);
    Ok(())
}

#[test]
fn dont_use_excludes_a_buffer_from_sizing_and_insertion() -> R<()> {
    let source = std::fs::read_to_string(data_dir().join("drive_limits.lib"))?
        .replace("cell ( BUF2 ) {", "cell ( BUF2 ) { dont_use : true;")
        .replace("cell ( BUF1 ) {", "cell ( BUF1 ) { dont_use : false;");
    let library = Library::from_ast(&parse_library(&source)?)?;
    assert!(library.cell("BUF2").is_some());
    let groups = cell_groups(&library);
    assert!(groups
        .iter()
        .flat_map(|group| &group.cells)
        .all(|cell| cell.name != "BUF1" && cell.name != "BUF2"));
    let buffers: Vec<_> = chronos::pnr_guidance::buffer_cells(&library)
        .into_iter()
        .map(|cell| cell.name)
        .collect();
    assert_eq!(buffers, ["BUF1", "BUFODD"]);
    Ok(())
}

#[test]
fn opt_in_json_includes_a_singleton_repeater_buffer() -> R<()> {
    let fixture = fixtures::by_name("inv_chain").unwrap();
    let default = fresh(fixture, &GuidanceOptions::default())?;
    assert!(default.buffer_cells.is_empty());
    assert!(serde_json::to_value(&default)?
        .get("buffer_cells")
        .is_none());

    let report = fresh(
        fixture,
        &GuidanceOptions {
            cell_groups: true,
            ..GuidanceOptions::default()
        },
    )?;
    assert!(report.cell_groups.is_empty());
    let json = report.to_json()?;
    let value: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(value["buffer_cells"].as_array().unwrap().len(), 1);
    assert_eq!(value["buffer_cells"][0]["name"], "BUF");
    assert_eq!(GuidanceReport::from_json(&json)?, report);
    Ok(())
}

#[test]
fn criticality_stays_within_zero_and_one() -> R<()> {
    for fixture in fixtures::ALL {
        let report = fresh(fixture, &GuidanceOptions::default())?;
        let period = |clock: &chronos_harness::report::Clock| clock.period_ps;
        let smallest = TimingReport::from_json(&std::fs::read_to_string(fixture.golden())?)?
            .clocks
            .iter()
            .map(period)
            .fold(None, |smallest: Option<f64>, p| {
                Some(smallest.map_or(p, |k| k.min(p)))
            });
        assert_eq!(
            report.summary.reference_slack_ps,
            smallest.map(chronos_harness::guidance::rounded),
            "{}",
            fixture.name
        );
        let mut timed = 0;
        for net in &report.nets {
            // The clock network is on no data path: its nets state nothing.
            let Some(criticality) = net.criticality else {
                assert_eq!(
                    (net.worst_setup_slack_ps, net.worst_hold_slack_ps),
                    (None, None),
                    "{net:?}"
                );
                continue;
            };
            timed += 1;
            assert!(
                (0.0..=1.0).contains(&criticality),
                "{} {net:?}",
                fixture.name
            );
            let expected = chronos::pnr_guidance::criticality(
                net.worst_setup_slack_ps.unwrap(),
                smallest.unwrap(),
                1.0,
            );
            assert!((criticality - expected).abs() <= TOLERANCE, "{net:?}");
        }
        assert!(timed > 0, "{}", fixture.name);
    }
    // A slack of T_ref is not critical, zero slack is critical, and a
    // negative slack is no more than fully critical.
    assert_eq!(chronos::pnr_guidance::criticality(100.0, 100.0, 1.0), 0.0);
    assert_eq!(chronos::pnr_guidance::criticality(0.0, 100.0, 1.0), 1.0);
    assert_eq!(chronos::pnr_guidance::criticality(-50.0, 100.0, 1.0), 1.0);
    assert_eq!(chronos::pnr_guidance::criticality(-50.0, 100.0, 2.0), 1.0);
    assert!((chronos::pnr_guidance::criticality(50.0, 100.0, 2.0) - 0.25).abs() < 1e-12);

    // The exponent scales the criticality of every net of a fixture.
    let linear = fresh(&fixtures::ALL[0], &GuidanceOptions::default())?;
    let squared = fresh(
        &fixtures::ALL[0],
        &GuidanceOptions {
            criticality_exponent: 2.0,
            ..GuidanceOptions::default()
        },
    )?;
    for (a, b) in linear.nets.iter().zip(&squared.nets) {
        let (a, b) = (a.criticality.unwrap(), b.criticality.unwrap());
        assert!((b - a * a).abs() <= 2.0 * TOLERANCE);
    }
    // A stated reference takes the place of the smallest period.
    let referenced = fresh(
        &fixtures::ALL[0],
        &GuidanceOptions {
            reference_slack_ps: Some(50.0),
            ..GuidanceOptions::default()
        },
    )?;
    assert_eq!(referenced.summary.reference_slack_ps, Some(50.0));
    for (a, b) in linear.nets.iter().zip(&referenced.nets) {
        let (a, b) = (a.criticality.unwrap(), b.criticality.unwrap());
        assert!(b >= a && b <= 1.0, "{a} {b}");
    }
    // Options that give no criticality are refused.
    for options in [
        GuidanceOptions {
            criticality_exponent: 0.0,
            ..GuidanceOptions::default()
        },
        GuidanceOptions {
            criticality_exponent: f64::NAN,
            ..GuidanceOptions::default()
        },
        GuidanceOptions {
            reference_slack_ps: Some(0.0),
            ..GuidanceOptions::default()
        },
        GuidanceOptions {
            reference_slack_ps: Some(f64::INFINITY),
            ..GuidanceOptions::default()
        },
    ] {
        assert!(fresh(&fixtures::ALL[0], &options).is_err(), "{options:?}");
    }
    Ok(())
}

#[test]
fn max_nets_keeps_the_most_critical_nets() -> R<()> {
    let fixture = &fixtures::ALL[1];
    let all = fresh(fixture, &GuidanceOptions::default())?;
    let some = fresh(
        fixture,
        &GuidanceOptions {
            max_nets: Some(3),
            ..GuidanceOptions::default()
        },
    )?;
    assert_eq!(some.nets.len(), 3);
    assert_eq!(some.summary.net_count, all.nets.len());
    assert!(some.summary.nets_truncated);
    assert!(!all.summary.nets_truncated);
    let mut most_critical: Vec<&NetReport> = all.nets.iter().collect();
    most_critical.sort_by(|a, b| {
        b.criticality
            .partial_cmp(&a.criticality)
            .unwrap()
            .then_with(|| a.net_name.cmp(&b.net_name))
    });
    assert_eq!(
        some.nets
            .iter()
            .map(|net| net.net_name.as_str())
            .collect::<Vec<_>>(),
        most_critical[..3]
            .iter()
            .map(|net| net.net_name.as_str())
            .collect::<Vec<_>>()
    );
    let every = fresh(
        fixture,
        &GuidanceOptions {
            max_nets: Some(100),
            ..GuidanceOptions::default()
        },
    )?;
    assert_eq!(every, all);
    Ok(())
}

#[test]
fn the_live_oracle_guidance_matches() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!("skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH");
        return Ok(());
    };
    for fixture in fixtures::lumped() {
        let library = design::library()?;
        let report = fresh(fixture, &GuidanceOptions::default())?;
        design::with_design(fixture, &library, fixture.sdc(), |netlist, _| {
            let (pins, nets) = oracle_objects(netlist);
            let pins: Vec<&str> = pins.iter().map(String::as_str).collect();
            let nets: Vec<&str> = nets.iter().map(String::as_str).collect();
            let run = StaRun::of(fixture).digits(6);
            let out = sta.guidance(&run, &pins, &nets)?;
            assert!(out.errors.is_empty(), "{}: {:?}", fixture.name, out.errors);
            check_nets(
                &report,
                &out.guidance,
                &pins_of(netlist),
                TOLERANCE,
                &|| fixture.name.to_owned(),
            );
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn the_live_oracle_checks_the_drive_limits() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!("skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH");
        return Ok(());
    };
    let (report, _, pins) = drive_limits(&GuidanceOptions::default())?;
    let oracle_pins: Vec<String> = pins.values().flatten().cloned().collect();
    let mut seen = std::collections::BTreeSet::new();
    let oracle_pins: Vec<&str> = oracle_pins
        .iter()
        .filter(|pin| seen.insert(pin.as_str()))
        .map(String::as_str)
        .collect();
    let nets: Vec<String> = pins.keys().cloned().collect();
    let nets: Vec<&str> = nets.iter().map(String::as_str).collect();
    let run = StaRun::new("drive_limits")
        .liberty(data_dir().join("drive_limits.lib"))
        .verilog(data_dir().join("drive_limits.v"))
        .sdc(data_dir().join("drive_limits.sdc"))
        .digits(6);
    let out = sta.guidance(&run, &oracle_pins, &nets)?;
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    check_nets(&report, &out.guidance, &pins, TOLERANCE, &|| {
        "drive_limits".to_owned()
    });
    assert_eq!(out.guidance.violations.len(), 4);
    let (_, engine, _) = drive_limits(&GuidanceOptions::default())?;
    check_violations(&engine, &out.guidance.violations);
    Ok(())
}

/// Every row the oracle states is a row of the guidance, with its limit and
/// value; returns the rows the guidance alone states.
fn check_violations<'a>(engine: &'a Guidance, oracle: &[Violator]) -> Vec<&'a LimitViolation> {
    let mut ours: Vec<&LimitViolation> = engine.violations.iter().collect();
    for theirs in oracle {
        let at = ours.iter().position(|v| {
            let kind = match ViolationKind::from(v.kind) {
                ViolationKind::MaxFanout => LimitKind::MaxFanout,
                ViolationKind::MaxTransition => LimitKind::MaxSlew,
                ViolationKind::MaxCapacitance => LimitKind::MaxCapacitance,
            };
            v.pin == theirs.pin
                && kind == theirs.kind
                && (v.limit - theirs.limit).abs() <= TOLERANCE
                && (v.value - theirs.value).abs() <= TOLERANCE
                && (v.slack - theirs.slack).abs() <= TOLERANCE
        });
        ours.remove(at.unwrap_or_else(|| panic!("no row for {theirs:?}: {ours:?}")));
    }
    ours
}

#[test]
fn the_default_transition_limit_applies_only_to_outputs() -> R<()> {
    // drive_limits without pin limits and with a 10 ps default.
    let source: String = std::fs::read_to_string(data_dir().join("drive_limits.lib"))?
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            !line.starts_with("max_transition :")
                && !line.starts_with("max_capacitance :")
                && !line.starts_with("max_fanout :")
        })
        .map(|line| {
            line.replace(
                "default_max_transition : 60.0",
                "default_max_transition : 10.0",
            ) + "\n"
        })
        .collect();
    let library = Library::from_ast(&parse_library(&source)?)?;
    let verilog = std::fs::read_to_string(data_dir().join("drive_limits.v"))?;
    let sdc = std::fs::read_to_string(data_dir().join("drive_limits.sdc"))?;
    let design = parse(&verilog)?;
    let module = design.module("drive_limits").ok_or("no module")?;
    let netlist = link(module, &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&sdc, &netlist, &library)?)?;
    let timing = chronos::sta::analyze(&netlist, &constraints)?;
    let engine = guidance(
        &netlist,
        &library,
        &constraints,
        &timing,
        &GuidanceOptions::default(),
    )?;

    // What OpenSTA 3.1.0 reports: the output pins alone.
    let outputs = [
        ("u1/ZN", 79.999992),
        ("ff1/Q", 39.0),
        ("u2/ZN", 26.999998),
        ("u3/ZN", 25.999998),
    ]
    .map(|(pin, value)| Violator {
        pin: pin.to_owned(),
        kind: LimitKind::MaxSlew,
        limit: 10.0,
        value,
        slack: 10.0 - value,
    });
    let alone: Vec<&str> = check_violations(&engine, &outputs)
        .into_iter()
        .filter(|v| ViolationKind::from(v.kind) == ViolationKind::MaxTransition)
        .map(|v| v.pin.as_str())
        .collect();
    assert!(alone.is_empty(), "{alone:?}");

    if let Some(sta) = OpenSta::discover()? {
        let path =
            std::env::temp_dir().join(format!("chronos-defaults-{}.lib", std::process::id()));
        std::fs::write(&path, &source)?;
        let run = StaRun::new("drive_limits")
            .liberty(&path)
            .verilog(data_dir().join("drive_limits.v"))
            .sdc(data_dir().join("drive_limits.sdc"))
            .digits(6);
        let out = sta.guidance(&run, &[], &[]);
        let _ = std::fs::remove_file(&path);
        let live = out?.guidance.violations;
        assert_eq!(live.len(), outputs.len(), "{live:?}");
        check_violations(&engine, &live);
    }
    Ok(())
}

#[test]
fn an_instance_name_with_the_marker_prefix_keeps_all_violations() -> R<()> {
    let text = std::fs::read_to_string(data_dir().join("drive_limits.txt"))?;
    let mut expected = parse_guidance(&text)?.violations;
    assert_eq!(expected.len(), 4);
    for row in &mut expected {
        row.pin = row.pin.replace("u1/", "CHRONOS_U1/");
    }
    let renamed = parse_guidance(&text.replace("u1/", "CHRONOS_U1/"))?;
    assert_eq!(renamed.violations, expected);
    Ok(())
}

#[test]
fn the_parser_keeps_a_violation_whose_slack_rounds_to_zero() {
    let text = "CHRONOS_CHECK_TYPES\nmax slew\n\n\
                Pin                                        Limit        Slew       Slack\n\
                u1/A                                     80.0000     80.0000     -0.0000 (VIOLATED)\n\
                u2/A                                     90.0000     80.0000     10.0000 (MET)\n";
    let parsed = parse_guidance(text).unwrap();
    let [violation] = parsed.violations.as_slice() else {
        panic!("{:?}", parsed.violations);
    };
    assert_eq!((violation.pin.as_str(), violation.slack), ("u1/A", 0.0));
}

#[test]
fn the_parser_reads_a_pin_no_path_passes() {
    let text = "CHRONOS_PIN\tu3/A\tmin\nGroup                                      Slack\n------------------------------------------------\nNo paths found.\n\
                CHRONOS_PIN\tff1/D\tmax\nGroup                                      Slack\n------------------------------------------------\npath delay                            -100.9605\nclk2                                    5.0\n\
                CHRONOS_NET\tn1\nNet n1\n Total capacitance: 108.000000\n Number of loads: 2\n";
    let parsed = parse_guidance(text).unwrap();
    assert_eq!(parsed.pins.get("u3/A"), None);
    assert_eq!(parsed.pins["ff1/D"], [None, Some(-100.9605)]);
    assert_eq!(parsed.nets["n1"].total_capacitance_ff, 108.0);
    assert_eq!(parsed.nets["n1"].loads, 2);
    assert!(parsed.violations.is_empty());
}

#[test]
fn the_parser_requires_complete_pin_and_net_measurements() {
    for (text, expected) in [
        (
            "CHRONOS_PIN\tff1/D\tmin\nGroup Slack\n----------------\nCHRONOS_NET\tn1\n",
            "pin \"ff1/D\" (min) did not report a slack or an explicit no-path result",
        ),
        (
            "CHRONOS_NET\tn1\nNumber of loads: 0\n",
            "net \"n1\" did not report total capacitance",
        ),
        (
            "CHRONOS_NET\tn1\nTotal capacitance: 0.0\n",
            "net \"n1\" did not report number of loads",
        ),
    ] {
        assert_eq!(parse_guidance(text).unwrap_err().to_string(), expected);
    }
    let parsed =
        parse_guidance("CHRONOS_NET\tn1\nTotal capacitance: 0.0\nNumber of loads: 0\n").unwrap();
    assert_eq!(parsed.nets["n1"].total_capacitance_ff, 0.0);
    assert_eq!(parsed.nets["n1"].loads, 0);
}

/// Exceptions on a path the clock network carries to an output, with the
/// setup slack OpenSTA 3.1.0 states at net `n2` under each: `None` where it
/// finds no path.
const CLOCK_EXCEPTIONS: [(&str, Option<f64>); 7] = [
    ("", Some(-51.64)),
    ("set_false_path -through [get_pins u2/ZN]", None),
    ("set_false_path -from [get_ports in1]", None),
    ("set_false_path -from [get_clocks ck]", None),
    (
        "set_multicycle_path 2 -through [get_pins u2/ZN]",
        Some(48.36),
    ),
    ("set_max_delay 300 -through [get_pins u2/ZN]", Some(198.36)),
    // Stages in an order the path does not take leave it as it was.
    (
        "set_false_path -through [get_pins u2/ZN] -through [get_pins u1/ZN]",
        Some(-51.64),
    ),
];

#[test]
fn a_clock_timed_at_an_output_honors_the_timing_exceptions() -> R<()> {
    let library = design::library()?;
    let fixture = fixtures::by_name("inv_chain").unwrap();
    let sta = OpenSta::discover()?;
    let path = std::env::temp_dir().join(format!("chronos-clock-exc-{}.sdc", std::process::id()));
    design::with_design(fixture, &library, fixture.sdc(), |netlist, _| {
        for (mode, (command, setup)) in ["", "set_propagated_clock [get_clocks ck]"]
            .into_iter()
            .flat_map(|mode| CLOCK_EXCEPTIONS.map(|case| (mode, case)))
        {
            let text = format!(
                "create_clock -name ck -period 100 [get_ports in1]\n\
                 set_input_transition 20 [get_ports in1]\n\
                 {mode}\n\
                 set_output_delay 5 -clock ck [get_ports out1]\n\
                 {command}\n"
            );
            let constraints = TimingConstraints::try_from(&sdc::parse(&text, netlist, &library)?)?;
            let timing = chronos::sta::analyze(netlist, &constraints)?;
            let report = GuidanceReport::from_guidance(
                fixture.top(),
                &guidance(
                    netlist,
                    &library,
                    &constraints,
                    &timing,
                    &GuidanceOptions::default(),
                )?,
            );
            let net = report.nets.iter().find(|net| net.net_name == "n2").unwrap();
            match (net.worst_setup_slack_ps, setup) {
                (Some(ours), Some(theirs)) => {
                    assert!((ours - theirs).abs() <= TOLERANCE, "{command}: {ours}")
                }
                (ours, theirs) => assert_eq!(ours, theirs, "{command}"),
            }
            if let Some(sta) = &sta {
                std::fs::write(&path, &text)?;
                let pins = pins_of(netlist);
                let oracle_pins: Vec<&str> = pins.values().flatten().map(String::as_str).collect();
                let oracle_pins: Vec<&str> = oracle_pins
                    .into_iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let nets: Vec<&str> = pins.keys().map(String::as_str).collect();
                let run = StaRun::of(fixture).sdc(&path).digits(6);
                let out = sta.guidance(&run, &oracle_pins, &nets)?;
                assert!(out.errors.is_empty(), "{command}: {:?}", out.errors);
                check_nets(&report, &out.guidance, &pins, TOLERANCE, &|| {
                    command.to_owned()
                });
            }
        }
        Ok(())
    })?;
    let _ = std::fs::remove_file(path);
    Ok(())
}
