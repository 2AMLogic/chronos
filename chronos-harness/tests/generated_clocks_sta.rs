//! `create_generated_clock` through `chronos::sdc` and `chronos::sta`,
//! against the oracle.
//!
//! The design is `tests/data/opensta/generated_clocks/divider.v`: a
//! divide-by-two flip-flop and an inverter that makes a second clock, with
//! paths within each generated domain and between it and the master. Each
//! `.sdc` file beside it is analyzed, and the slack, the arrival and the
//! required time of every endpoint under each analysis are compared within
//! 1e-4 ps with what OpenSTA 3.1.0 printed for it, captured next to the file
//! with
//!
//! ```text
//! OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- --raw \
//!     --top divider --lib fixtures/chronos_test_stdcells.lib --verilog <divider.v> --sdc <case.sdc>
//! ```

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, TimingConstraints};
use chronos_harness::design;
use chronos_harness::fixtures;
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::TimingReport;

type R<T> = Result<T, Box<dyn Error>>;

const TOLERANCE_PS: f64 = 1e-4;

const CASES: [&str; 8] = [
    "early_late",
    "ideal",
    "ideal_generated",
    "ideal_master",
    "io",
    "propagated",
    "ratios",
    "stated",
];

fn data(file: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/opensta/generated_clocks")
        .join(file)
}

fn analyze(case: &str) -> R<TimingReport> {
    let library = design::library()?;
    let source = fs::read_to_string(data("divider.v"))?;
    let parsed = parse(&source)?;
    let module = parsed.module("divider").ok_or("no module")?;
    let netlist = link(module, &library)?;
    let text = fs::read_to_string(data(&format!("{case}.sdc")))?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    Ok(TimingReport::from_sta("divider", &constraints, &result))
}

/// Slack, arrival and required time by endpoint and analysis.
fn endpoints(report: &TimingReport) -> BTreeMap<String, [f64; 3]> {
    report
        .paths
        .iter()
        .map(|path| {
            (
                format!("{} {}", path.endpoint, path.analysis),
                [path.slack_ps, path.arrival_ps, path.required_ps],
            )
        })
        .collect()
}

/// What differs between the analysis of `case` and the oracle's report.
fn differences(case: &str, oracle: &TimingReport) -> R<Vec<String>> {
    let native = analyze(case)?;
    let mut found = Vec::new();
    let clocks = |report: &TimingReport| -> BTreeMap<String, (f64, Vec<f64>)> {
        report
            .clocks
            .iter()
            .map(|c| (c.name.clone(), (c.period_ps, c.waveform_ps.clone())))
            .collect()
    };
    // The oracle prints periods to two decimals.
    let (ours, theirs) = (clocks(&native), clocks(oracle));
    if ours.keys().ne(theirs.keys())
        || ours.iter().zip(&theirs).any(|((_, a), (_, b))| {
            (a.0 - b.0).abs() > 0.005 || a.1.iter().zip(&b.1).any(|(a, b)| (a - b).abs() > 0.005)
        })
    {
        found.push(format!("clocks: {ours:?} against {theirs:?}"));
    }
    let (ours, theirs) = (endpoints(&native), endpoints(oracle));
    for key in ours
        .keys()
        .chain(theirs.keys().filter(|k| !ours.contains_key(*k)))
    {
        match (ours.get(key), theirs.get(key)) {
            (Some(a), Some(b)) if a.iter().zip(b).all(|(a, b)| (a - b).abs() <= TOLERANCE_PS) => {}
            (a, b) => found.push(format!("{key}: {a:?} against {b:?}")),
        }
    }
    Ok(found)
}

#[test]
fn generated_clocks_match_the_captured_oracle_reports() -> R<()> {
    let mut all = Vec::new();
    for case in CASES {
        let oracle = parse_report(&fs::read_to_string(data(&format!("{case}.txt")))?)?;
        assert!(!oracle.paths.is_empty(), "{case}");
        all.extend(
            differences(case, &oracle)?
                .into_iter()
                .map(|difference| format!("{case}: {difference}")),
        );
    }
    assert!(all.is_empty(), "{}", all.join("\n"));
    Ok(())
}

#[test]
fn generated_clocks_match_the_live_oracle() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!(
            "skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle"
        );
        return Ok(());
    };
    for case in CASES {
        let run = StaRun::new("divider")
            .liberty(fixtures::cells())
            .verilog(data("divider.v"))
            .sdc(data(&format!("{case}.sdc")));
        let out = sta.report(&run)?;
        assert!(out.errors.is_empty(), "{case}: {:?}", out.errors);
        let found = differences(case, &out.report)?;
        assert!(found.is_empty(), "{case}: {found:#?}");
    }
    Ok(())
}

const MASTER: &str = "create_clock -name clk -period 100 -waveform {60 90} [get_ports clk]\n\
                      set_input_transition 0 [get_ports clk]\n";

/// The period and the waveform of each clock, by name.
type Clocks = BTreeMap<String, (f64, Vec<f64>)>;

/// What the SDC reader and the conversion make of `sdc` on the netlist
/// `verilog`: the clocks, or the message of the error.
fn clocks_of(verilog: &str, sdc: &str) -> R<Result<Clocks, String>> {
    let library = design::library()?;
    let parsed = parse(verilog)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let constraints = match sdc::parse(sdc, &netlist, &library) {
        Ok(constraints) => constraints,
        Err(error) => return Ok(Err(error.to_string())),
    };
    Ok(TimingConstraints::try_from(&constraints)
        .map(|timing| {
            timing
                .clocks
                .into_iter()
                .map(|(name, clock)| (name, (clock.period, clock.waveform)))
                .collect()
        })
        .map_err(|error| error.to_string()))
}

fn divider(commands: &str) -> R<Result<Clocks, String>> {
    let verilog = fs::read_to_string(data("divider.v"))?;
    clocks_of(&verilog, &format!("{MASTER}{commands}\n"))
}

/// The waveforms OpenSTA 3.1.0 prints for each ratio of a `{60 90}` clock of
/// 100 ps.
#[test]
fn a_generated_clock_takes_its_period_and_edges_from_the_master() -> R<()> {
    for (options, period, waveform) in [
        ("-divide_by 1", 100.0, [60.0, 90.0]),
        ("-divide_by 2", 200.0, [60.0, 160.0]),
        ("-divide_by 3", 300.0, [180.0, 270.0]),
        ("-divide_by 4", 400.0, [60.0, 260.0]),
        ("-divide_by 5", 500.0, [300.0, 450.0]),
        ("-divide_by 6", 600.0, [360.0, 540.0]),
        ("-divide_by 8", 800.0, [60.0, 460.0]),
        ("-multiply_by 3", 100.0 / 3.0, [20.0, 30.0]),
        ("-multiply_by 4 -invert", 25.0, [22.5, 40.0]),
        ("-divide_by 1 -invert", 100.0, [90.0, 160.0]),
    ] {
        let found = divider(&format!(
            "create_generated_clock -source [get_ports clk] {options} [get_pins ffdiv/Q]"
        ))??;
        // Without -name the clock takes the name of its pin.
        let (found_period, found_waveform) = &found["ffdiv/Q"];
        assert!((found_period - period).abs() < 1e-9, "{options}");
        for (found, expected) in found_waveform.iter().zip(waveform) {
            assert!((found - expected).abs() < 1e-9, "{options}: {found}");
        }
    }
    // A clock derived from one defined after it.
    let chain = divider(
        "create_generated_clock -name b -source [get_pins u2/A] -master_clock a \
         -divide_by 2 [get_pins ffg2/Q]\n\
         create_generated_clock -name a -source [get_ports clk] -divide_by 2 [get_pins ffg1/Q]",
    );
    // `-master_clock` names a clock defined before the command.
    assert!(chain?.is_err());
    let chain = divider(
        "create_generated_clock -name b -source [get_pins u2/A] -divide_by 2 [get_pins ffg2/Q]\n\
         create_generated_clock -name a -source [get_ports clk] -divide_by 2 [get_pins ffg1/Q]",
    )??;
    assert_eq!(chain["b"].0, 400.0);
    Ok(())
}

#[test]
fn what_is_not_read_of_a_generated_clock_is_a_diagnostic() -> R<()> {
    let source = "-source [get_ports clk]";
    for (command, expected) in [
        (format!("{source} -edges {{1 3 5}}"), "unknown flag -edges"),
        (
            format!("{source} -duty_cycle 50"),
            "unknown flag -duty_cycle",
        ),
        (
            format!("{source} -edge_shift {{0 0 0}}"),
            "unknown flag -edge_shift",
        ),
        (format!("{source} -add"), "unknown flag -add"),
        (
            format!("{source} -combinational"),
            "unknown flag -combinational",
        ),
        (source.to_owned(), "one of -divide_by and -multiply_by"),
        (
            format!("{source} -divide_by 2 -multiply_by 2"),
            "one of -divide_by and -multiply_by",
        ),
        (format!("{source} -divide_by 0"), "positive integer"),
        (format!("{source} -multiply_by 1.5"), "positive integer"),
        ("-divide_by 2".to_owned(), "-source <port or pin>"),
        (
            "-source [get_clocks clk] -divide_by 2".to_owned(),
            "one port or pin",
        ),
        (
            format!("{source} -divide_by 2 -master_clock no"),
            "no clock \"no\"",
        ),
        (format!("{source} -name clk -divide_by 2"), "defined twice"),
    ] {
        let error = divider(&format!(
            "create_generated_clock {command} [get_pins ffdiv/Q]"
        ))?
        .expect_err(&command);
        assert!(error.contains(expected), "{command}: {error}");
    }
    Ok(())
}

#[test]
fn a_missing_or_ambiguous_master_and_a_loop_are_errors() -> R<()> {
    for (commands, expected) in [
        (
            "create_generated_clock -name g -source [get_ports din] -divide_by 2 \
             [get_pins ffdiv/Q]",
            "no master clock",
        ),
        (
            "create_clock -name other -period 10\n\
             create_generated_clock -name g -source [get_ports clk] -master_clock other \
             -divide_by 2 [get_pins ffdiv/Q]",
            "no master clock",
        ),
        (
            "create_generated_clock -name a -source [get_pins u3/A] -divide_by 2 \
             [get_pins ffg1/Q]\n\
             create_generated_clock -name b -source [get_pins u2/A] -divide_by 2 \
             [get_pins ffg2/Q]",
            "form a loop",
        ),
        (
            "create_generated_clock -name g -source [get_pins ffdiv/Q] -divide_by 2 \
             [get_pins ffdiv/Q]",
            "form a loop",
        ),
        (
            "create_generated_clock -name g -source [get_ports clk] -divide_by 2 \
             [get_ports clk]",
            "already in use",
        ),
    ] {
        let error = divider(commands)?.expect_err(commands);
        assert!(error.contains(expected), "{commands}: {error}");
    }

    let mux = "module top (a, b, s, d, q);\n  input a, b, s, d;\n  output q;\n  wire m;\n  \
               MUX2 u (.A(a), .B(b), .S(s), .Z(m));\n  DFF f (.CK(m), .D(d), .Q(q));\nendmodule\n";
    let two = "create_clock -name a -period 10 [get_ports a]\n\
               create_clock -name b -period 20 [get_ports b]\n\
               set_input_transition 0 [get_ports {a b}]\n\
               create_generated_clock -name g -source [get_pins u/Z] -divide_by 2 [get_pins f/Q]";
    let error = clocks_of(mux, two)?.expect_err("two masters");
    assert!(error.contains("needs -master_clock"), "{error}");
    let chosen = clocks_of(mux, &format!("{two} -master_clock b"))??;
    assert_eq!(chosen["g"].0, 40.0);
    Ok(())
}

/// Constraints built without a file are checked by the analysis.
#[test]
fn the_analysis_refuses_a_generated_clock_without_a_master_and_a_loop() -> R<()> {
    let library = design::library()?;
    let verilog = fs::read_to_string(data("divider.v"))?;
    let parsed = parse(&verilog)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let text = fs::read_to_string(data("propagated.sdc"))?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    for (master, expected) in [("gone", "undefined clock"), ("div2", "a loop")] {
        let mut broken = constraints.clone();
        let clock = broken.clocks.get_mut("div2").ok_or("div2")?;
        clock.generated.as_mut().ok_or("generated")?.master = master.to_owned();
        let error = sta::analyze(&netlist, &broken)
            .expect_err(master)
            .to_string();
        assert!(error.contains(expected), "{master}: {error}");
    }
    Ok(())
}
