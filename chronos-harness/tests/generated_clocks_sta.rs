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

mod common;

use common::live_oracle;
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

use chronos::graph::GraphError;
use chronos::netlist::{link, parse, NetId, Terminal};
use chronos::sdc;
use chronos::sta::{self, AnalysisOptions, SdcConversionError, TimingConstraints};
use chronos_harness::design;
use chronos_harness::fixtures;
use chronos_harness::opensta::{parse_report, StaRun};
use chronos_harness::report::{Analysis, PathReport, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

const TOLERANCE_PS: f64 = 1e-4;

const CASES: [&str; 19] = [
    "combinational",
    "combinational_ideal",
    "duty_cycle",
    "duty_cycle_inverted",
    "early_late",
    "edges",
    "edges_asymmetric",
    "edges_late",
    "edges_late_shifted",
    "edges_next_cycle",
    "edges_propagated",
    "edges_shifted",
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
    let source = fs::read_to_string(data("divider.v"))?;
    let text = fs::read_to_string(data(&format!("{case}.sdc")))?;
    analyze_text(&source, &text)
}

fn analyze_text(verilog: &str, text: &str) -> R<TimingReport> {
    let library = design::library()?;
    let parsed = parse(verilog)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(text, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
    Ok(TimingReport::from_sta(
        &netlist.module,
        &constraints,
        &result,
    ))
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
    // The raw reports print periods and waveforms to four decimal places.
    let (ours, theirs) = (clocks(&native), clocks(oracle));
    if ours.keys().ne(theirs.keys())
        || ours.iter().zip(&theirs).any(|((_, a), (_, b))| {
            (a.0 - b.0).abs() > 0.00005
                || a.1.len() != b.1.len()
                || a.1.iter().zip(&b.1).any(|(a, b)| (a - b).abs() > 0.00005)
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
    let Some(sta) = live_oracle()? else {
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
        ("-multiply_by 2 -duty_cycle 0", 50.0, [30.0, 45.0]),
        ("-duty_cycle 100 -multiply_by 2", 50.0, [30.0, 80.0]),
        ("-multiply_by 2 -invert -duty_cycle 25", 50.0, [42.5, 80.0]),
        ("-edges {2 4 7}", 270.0, [90.0, 190.0]),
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

/// OpenSTA 3.1.0 waveforms and refusals from #333, with the insertion
/// restriction before and after the waveform options.
#[test]
fn combinational_waveforms_are_independent_of_flag_order() -> R<()> {
    let library = design::library()?;
    let verilog = fs::read_to_string(data("divider.v"))?;
    let parsed = parse(&verilog)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let command = |options: &str| {
        format!(
            "create_clock -name clk -period 100 -waveform {{5 35}} [get_ports clk]\n\
             set_input_transition 0 [get_ports clk]\n\
             create_generated_clock -name g -source [get_ports clk] {options} [get_pins ckbuf/Z]"
        )
    };
    let orders = |flags: &str| {
        [
            format!("-combinational {flags}"),
            format!("{flags} -combinational"),
        ]
    };
    for (flags, period, waveform) in [
        ("", 100.0, [5.0, 35.0]),
        ("-divide_by 1", 100.0, [5.0, 35.0]),
        ("-invert", 100.0, [35.0, 105.0]),
        ("-multiply_by 2", 50.0, [2.5, 17.5]),
        ("-edges {1 3 5}", 200.0, [5.0, 105.0]),
        ("-multiply_by 2 -duty_cycle 25", 50.0, [2.5, 15.0]),
        ("-multiply_by 2 -duty_cycle 25 -invert", 50.0, [15.0, 52.5]),
    ] {
        for options in orders(flags) {
            let sdc = sdc::parse(&command(&options), &netlist, &library)?;
            let timing = TimingConstraints::try_from(&sdc)?;
            let g = &timing.clocks["g"];
            assert!(g.generated.as_ref().unwrap().combinational, "{options}");
            assert_eq!(g.period, period, "{options}");
            assert_eq!(g.waveform, waveform, "{options}");
        }
    }
    for (flags, offending) in [
        ("-divide_by 2", "-combinational"),
        ("-duty_cycle 25", "-duty_cycle"),
    ] {
        for options in orders(flags) {
            let text = command(&options);
            let error = sdc::parse(&text, &netlist, &library).expect_err(&options);
            assert_eq!(
                &text[error.span.start.offset..error.span.end.offset],
                offending,
                "{options}"
            );
        }
    }
    Ok(())
}

#[test]
fn what_is_not_read_of_a_generated_clock_is_a_diagnostic() -> R<()> {
    let source = "-source [get_ports clk]";
    for (command, expected) in [
        (format!("{source} -add"), "-name with -add"),
        (format!("{source} -add -name g"), "-master_clock with -add"),
        (
            format!("{source} -combinational -divide_by 2"),
            "-divide_by 1 with -combinational",
        ),
        (
            source.to_owned(),
            "exactly one of -divide_by, -multiply_by and -edges",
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
        (
            format!("{source} -name clk -divide_by 2"),
            "no master clock",
        ),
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
fn equivalent_shifted_edges_report_the_same_hold_cycle() -> R<()> {
    let text = fs::read_to_string(data("edges_late_shifted.sdc"))?;
    let equivalent = text.replace(
        "-edges {5 6 7} -edge_shift {5 5 5}",
        "-edges {1 2 3} -edge_shift {205 205 205}",
    );
    let report = analyze_text(&fs::read_to_string(data("divider.v"))?, &equivalent)?;
    assert_times(
        path(&report, "ffm2/D", Analysis::Min)?,
        [256.70, 213.32, 43.38],
    );
    assert_eq!(report.paths, analyze("edges_late_shifted")?.paths);
    Ok(())
}

#[test]
fn late_selected_edges_keep_the_exact_master_period() -> R<()> {
    let verilog = fs::read_to_string(data("divider.v"))?;
    let text = fs::read_to_string(data("edges.sdc"))?
        .replace("{10 40}", "{0.2 50}")
        .replace("{1 3 5}", "{163 164 165}");
    let report = analyze_text(&verilog, &text)?;
    let clock = report
        .clocks
        .iter()
        .find(|clock| clock.name == "gen")
        .unwrap();
    // The selected rises are one cycle apart even though the rounded
    // absolute timestamps differ by 100.00000000000091 ps.
    assert_eq!(clock.period_ps, 100.0);
    assert_eq!(clock.waveform_ps, [8100.2, 8150.0]);
    assert_eq!(endpoints(&report).len(), 18);
    assert_times(
        path(&report, "ffm2/D", Analysis::Min)?,
        [8041.9, 8003.52, 38.38],
    );
    Ok(())
}

#[test]
fn decimal_shifts_can_cancel_a_cycle_or_leave_a_short_period() -> R<()> {
    let verilog = fs::read_to_string(data("divider.v"))?;
    let text = fs::read_to_string(data("edges.sdc"))?.replace(
        "-edges {1 3 5}",
        "-edges {1 2 3} -edge_shift {128.2 98.7 29.2}",
    );
    let report = analyze_text(&verilog, &text)?;
    let clock = report
        .clocks
        .iter()
        .find(|clock| clock.name == "gen")
        .unwrap();
    assert_eq!(clock.period_ps, 1.0);
    assert_eq!(clock.waveform_ps, [138.2, 138.7]);
    assert_eq!(endpoints(&report).len(), 18);

    let zero = text.replace("128.2 98.7 29.2", "128.2 98.2 28.2");
    let error = analyze_text(&verilog, &zero).unwrap_err();
    assert!(matches!(error.downcast_ref::<SdcConversionError>(),
        Some(SdcConversionError::InvalidGeneratedWaveform { clock, .. }) if clock == "gen"));
    Ok(())
}

#[test]
fn a_child_of_late_edges_uses_the_masters_relative_edge_spacing() -> R<()> {
    let verilog = fs::read_to_string(data("divider.v"))?;
    let text = fs::read_to_string(data("edges.sdc"))?
        .replace("{10 40}", "{90.2 110.2}")
        .replace("{1 3 5}", "{163 164 165}");
    let report = analyze_text(
        &verilog,
        &format!(
            "{text}\ncreate_generated_clock -name kid -source [get_pins ffdiv/Q] \
                -edges {{1 2 4}} [get_pins gbuf/Z]"
        ),
    )?;
    let kid = report
        .clocks
        .iter()
        .find(|clock| clock.name == "kid")
        .unwrap();
    assert_eq!(kid.period_ps, 120.0);
    assert_eq!(kid.waveform_ps, [8190.2, 8210.2]);
    assert_eq!(endpoints(&report).len(), 18);
    // Across the 600 ps common period the tightest pair has a 20 ps
    // setup separation and coincident hold edges, even at this offset.
    assert_times(
        path(&report, "ffg1/D", Analysis::Max)?,
        [8336.4, 8298.85, -37.55],
    );
    assert_times(
        path(&report, "ffg1/D", Analysis::Min)?,
        [8233.4, 8193.54, 39.86],
    );
    Ok(())
}

#[test]
fn generated_waveform_errors_are_reported_after_resolving_the_master() -> R<()> {
    let library = design::library()?;
    let verilog = fs::read_to_string(data("divider.v"))?;
    let parsed = parse(&verilog)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let bad_period = "the derived period must be finite and positive";
    for (period, edges, shifts, reason) in [
        ("100", "1 2 5", "0 0 -200", bad_period),
        ("100", "1 2 5", "0 0 -201", bad_period),
        ("1e308", "1 2 5", "0 0 0", bad_period),
        (
            "1e308",
            "1 2 3",
            "0 1.7e308 0",
            "the derived edge times must be finite",
        ),
        (
            "1e308",
            "1 2 3",
            "1e308 0 1e308",
            "the derived edge times must be finite",
        ),
    ] {
        let src = format!(
            "create_clock -period {period} [get_ports clk]\n\
             set_input_transition 0 [get_ports clk]\n\
             create_generated_clock -name g -source [get_ports clk] -edges {{{edges}}} \
                 -edge_shift {{{shifts}}} [get_pins ffdiv/Q]"
        );
        let sdc = sdc::parse(&src, &netlist, &library)?;
        assert_eq!(
            TimingConstraints::try_from(&sdc).unwrap_err(),
            SdcConversionError::InvalidGeneratedWaveform {
                clock: "g".into(),
                reason
            },
            "{src}"
        );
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
        // Alone on its pin, the clock is its own -source: the divider
        // before the pin is not a combinational path to a master.
        (
            "create_generated_clock -name g -source [get_pins ffdiv/Q] -divide_by 2 \
             [get_pins ffdiv/Q]",
            "no master clock",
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

fn path<'a>(report: &'a TimingReport, endpoint: &str, analysis: Analysis) -> R<&'a PathReport> {
    report
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
        .ok_or_else(|| format!("no {analysis} path to {endpoint}").into())
}

#[track_caller]
fn assert_times(path: &PathReport, [arrival, required, slack]: [f64; 3]) {
    for (found, expected) in [
        (path.arrival_ps, arrival),
        (path.required_ps, required),
        (path.slack_ps, slack),
    ] {
        assert!(
            (found - expected).abs() <= TOLERANCE_PS,
            "{path:?}: {found} != {expected}"
        );
    }
}

#[test]
fn insertion_delay_passes_through_the_selected_master_terminal() -> R<()> {
    let verilog = r"
        module top (clk, d, s, q);
          input clk, d, s;
          output q;
          wire short_path, stage, long_path, g;
          BUF short_buf (.A(clk), .Z(short_path));
          BUF long_buf1 (.A(clk), .Z(stage));
          BUF long_buf2 (.A(stage), .Z(long_path));
          MUX2 mux (.A(short_path), .B(long_path), .S(s), .Z(g));
          DFF capture (.CK(g), .D(d), .Q(q));
        endmodule
    ";
    // OpenSTA 3.1.0 reports different early and late insertion delays
    // when only the -source pin changes.
    for (pin, min, max) in [
        ("A", [69.975, -12.0, 81.975], [73.875, 88.0, 14.125]),
        ("B", [89.375, -12.0, 101.375], [93.275, 88.0, -5.275]),
    ] {
        let text = format!(
            "create_clock -name clk -period 100 [get_ports clk]\n\
             set_input_transition 20 [get_ports clk]\n\
             create_generated_clock -name g -source [get_pins mux/{pin}] \
                 -divide_by 1 [get_pins mux/Z]\n\
             set_propagated_clock [get_clocks {{clk g}}]\n\
             set_output_delay 12 -clock clk [get_ports q]"
        );
        let report = analyze_text(verilog, &text)?;
        assert_times(path(&report, "q", Analysis::Min)?, min);
        assert_times(path(&report, "q", Analysis::Max)?, max);
    }
    Ok(())
}

#[test]
fn clock_reconvergence_uses_the_path_through_the_selected_master_terminal() -> R<()> {
    let verilog = r"
        module top (a, b, d, s, q);
          input a, b, d, s;
          output q;
          wire short_path, stage, long_path, g, data;
          BUF short_buf (.A(a), .Z(short_path));
          BUF long_buf1 (.A(b), .Z(stage));
          BUF long_buf2 (.A(stage), .Z(long_path));
          MUX2 mux (.A(short_path), .B(long_path), .S(s), .Z(g));
          DFF launch (.CK(a), .D(d), .Q(data));
          DFF capture (.CK(g), .D(data), .Q(q));
        endmodule
    ";
    for (pin, credit, min, max) in [
        ("A", 4.0, [34.2, 53.25, -19.05], [41.2, 142.0, 100.8]),
        ("B", 0.0, [34.2, 76.65, -42.45], [41.2, 157.4, 116.2]),
        // At the mux output both master ports reach the source. Hold uses
        // the longer branch B and setup uses A. The two bounds come from
        // different ports, so there is no shared master waveform credit.
        ("Z", 0.0, [34.2, 76.65, -42.45], [41.2, 138.0, 96.8]),
    ] {
        let text = format!(
            "create_clock -name clk -period 100 [get_ports {{a b}}]\n\
             set_input_transition 20 [get_ports {{a b d}}]\n\
             set_input_delay 20 -clock clk [get_ports d]\n\
             create_generated_clock -name g -source [get_pins mux/{pin}] \
                 -divide_by 1 [get_pins mux/Z]\n\
             set_propagated_clock [get_clocks {{clk g}}]\n\
             set_clock_latency -source -early 5 [get_clocks clk]\n\
             set_clock_latency -source -late 9 [get_clocks clk]\n\
             set_output_delay 12 -clock clk [get_ports q]"
        );
        let report = analyze_text(verilog, &text)?;
        for (analysis, expected) in [(Analysis::Min, min), (Analysis::Max, max)] {
            let path = path(&report, "capture/D", analysis)?;
            // Only -source A shares the launch port under both bounds.
            assert_times(path, expected);
            let found = path
                .adjustments
                .iter()
                .find(|a| a.label == "clock reconvergence pessimism");
            assert_eq!(
                found.map_or(0.0, |a| a.delay_ps.abs()),
                credit,
                "{pin} {analysis}"
            );
        }
    }
    Ok(())
}

#[test]
fn selected_master_transition_survives_clock_reconvergence() -> R<()> {
    let verilog = r"
        module top (clk, d, s, q);
          input clk, d, s;
          output q;
          wire c, a, b, m, g, data;
          BUF common (.A(clk), .Z(c));
          BUF direct (.A(c), .Z(a));
          INV inverted (.A(c), .ZN(b));
          MUX2 mux (.A(a), .B(b), .S(s), .Z(m));
          BUF branch (.A(m), .Z(g));
          DFF launch (.CK(a), .D(d), .Q(data));
          DFF capture (.CK(g), .D(data), .Q(q));
        endmodule
    ";
    let text = "create_clock -name clk -period 100 [get_ports clk]\n\
                set_input_transition 20 [get_ports {clk d}]\n\
                set_input_delay 20 -clock clk [get_ports d]\n\
                create_generated_clock -name g -source [get_pins common/Z] \
                    -edges {2 3 4} [get_pins branch/Z]\n\
                set_propagated_clock [get_clocks {clk g}]\n\
                set_clock_latency -source -early -rise 5 [get_clocks clk]\n\
                set_clock_latency -source -late -rise 9 [get_clocks clk]\n\
                set_clock_latency -source -early -fall 8 [get_clocks clk]\n\
                set_clock_latency -source -late -fall 20 [get_clocks clk]\n\
                set_output_delay 12 -clock clk [get_ports q]";
    let report = analyze_text(verilog, text)?;
    // OpenSTA 3.1.0 traces the generated rise back through the inverted
    // branch to the master fall. Both paths share only the common prefix.
    for (analysis, times, credit) in [
        (Analysis::Min, [175.985, 162.556, 13.429], -4.0),
        (Analysis::Max, [82.985, 142.7625, 59.7775], 4.0),
    ] {
        let found = path(&report, "capture/D", analysis)?;
        assert_times(found, times);
        let reconvergence = found
            .adjustments
            .iter()
            .find(|term| term.label == "clock reconvergence pessimism")
            .unwrap();
        assert_eq!(reconvergence.delay_ps, credit);
    }

    let duty_sdc = text.replace("-edges {2 3 4}", "-multiply_by 2 -duty_cycle 20 -invert");
    let generated_launch = "\ncreate_generated_clock -name k -source [get_ports clk] \
                               -edges {1 2 3} [get_pins launch/CK]\n\
                             set_propagated_clock [get_clocks k]";
    // Against the primary launch clock the capture's two insertion bounds
    // select different master transitions. With a generated launch clock
    // both insertion paths reach a common pin with at least 4 ps of spread.
    for (extra, hold, setup, credit) in [
        (
            "",
            [175.985, 176.556, -0.571],
            [82.985, 88.8875, 5.9025],
            0.0,
        ),
        (
            generated_launch,
            [175.985, 172.556, 3.429],
            [82.985, 92.8875, 9.9025],
            4.0,
        ),
    ] {
        let report = analyze_text(verilog, &format!("{duty_sdc}{extra}"))?;
        for (analysis, times, signed) in [
            (Analysis::Min, hold, -credit),
            (Analysis::Max, setup, credit),
        ] {
            let found = path(&report, "capture/D", analysis)?;
            assert_times(found, times);
            let term = found
                .adjustments
                .iter()
                .find(|term| term.label == "clock reconvergence pessimism");
            assert_eq!(
                term.map(|term| term.delay_ps),
                (credit > 0.0).then_some(signed)
            );
        }
    }
    Ok(())
}

#[test]
fn a_generated_clock_input_port_can_launch_data_and_set_its_transition() -> R<()> {
    let verilog = r"
        module top (clk, din, q);
          input clk, din;
          output q;
          BUF buffer (.A(din), .Z(q));
        endmodule
    ";
    let text = "create_clock -name clk -period 100 [get_ports clk]\n\
                set_input_transition 0 [get_ports clk]\n\
                create_generated_clock -name g -source [get_ports clk] \
                    -divide_by 2 [get_ports din]\n\
                set_output_delay 12 -clock clk [get_ports q]\n";
    let delayed = analyze_text(
        verilog,
        &format!(
            "{text}set_input_transition 0 [get_ports din]\n\
                         set_input_delay 120 -clock clk [get_ports din]"
        ),
    )?;
    // OpenSTA 3.1.0 keeps the clock path for hold and the data path for setup.
    // The two clock edges tie on hold slack, so check the delay from the edge.
    let hold = path(&delayed, "q", Analysis::Min)?;
    let reference = hold.launch_reference.ok_or("no hold launch reference")?;
    assert!((hold.arrival_ps - reference.edge_ps - 14.0).abs() <= TOLERANCE_PS);
    assert!((hold.slack_ps - 26.0).abs() <= TOLERANCE_PS);
    let setup = path(&delayed, "q", Analysis::Max)?;
    assert_times(setup, [134.0, 88.0, -46.0]);
    assert_eq!(
        setup
            .launch_reference
            .ok_or("no input reference")?
            .input_delay_ps,
        120.0
    );

    let transition_only = analyze_text(
        verilog,
        &format!("{text}set_input_transition 20 [get_ports din]"),
    )?;
    for (analysis, slack) in [(Analysis::Min, 32.0), (Analysis::Max, 68.0)] {
        let path = path(&transition_only, "q", analysis)?;
        let reference = path.launch_reference.ok_or("no clock launch reference")?;
        assert!((path.arrival_ps - reference.edge_ps - 20.0).abs() <= TOLERANCE_PS);
        assert!((path.slack_ps - slack).abs() <= TOLERANCE_PS);
    }
    Ok(())
}

#[test]
fn master_discovery_does_not_levelize_an_unrelated_clear_loop() -> R<()> {
    let library = design::library()?;
    let parsed = parse(
        r"
        module top (clk, d, q);
          input clk, d;
          output q;
          wire g;
          BUF clkbuf (.A(clk), .Z(g));
          DFFRN ff (.CK(g), .D(d), .RN(q), .Q(q));
        endmodule
        ",
    )?;
    let netlist = link(&parsed.modules[0], &library)?;
    let text = "create_clock -name clk -period 100 [get_ports clk]\n\
                set_input_transition 0 [get_ports {clk d}]\n\
                set_input_delay 20 -clock clk [get_ports d]\n\
                set_output_delay 12 -clock clk [get_ports q]\n\
                create_generated_clock -name g -source [get_pins clkbuf/A] \
                    -divide_by 1 [get_pins clkbuf/Z]\n";
    let constraints = TimingConstraints::try_from(&sdc::parse(text, &netlist, &library)?)?;
    let result = sta::analyze_with_options(
        &netlist,
        &constraints,
        None,
        &AnalysisOptions {
            clear_preset_arcs: false,
            ..AnalysisOptions::default()
        },
    )?;
    assert!(result
        .paths
        .iter()
        .any(|path| path.endpoint == "ff/D" && path.clock == "g"));
    assert!(matches!(
        sta::analyze(&netlist, &constraints),
        Err(sta::StaError::Graph(GraphError::Loop { .. }))
    ));

    // If SDC cuts the master's path to -source, there is no master there.
    let cut = format!("{text}set_disable_timing [get_ports clk]\n");
    let error = TimingConstraints::try_from(&sdc::parse(&cut, &netlist, &library)?).unwrap_err();
    assert_eq!(
        error,
        SdcConversionError::MissingMaster { clock: "g".into() }
    );
    Ok(())
}

#[test]
fn combinational_inversion_wraps_the_fall_without_an_explicit_edge_list() -> R<()> {
    let verilog = fs::read_to_string(data("divider.v"))?;
    let text = fs::read_to_string(data("edges_next_cycle.sdc"))?;
    // OpenSTA 3.1.0 selects the master rise for both generated falls.
    // Only -edges keeps the fall in the cycle after the generated rise.
    for (options, hold) in [
        ("-combinational -invert", [37.2, 14.38, 22.82]),
        (
            "-combinational -edges {2 3 4} -edge_shift {5 3 5}",
            [140.2, 114.38, 25.82],
        ),
    ] {
        let sdc = text.replace("-edges {2 3 4} -edge_shift {5 3 5}", options);
        let report = analyze_text(&verilog, &sdc)?;
        assert_times(path(&report, "ffdiv/D", Analysis::Min)?, hold);
    }
    Ok(())
}

#[test]
fn inverted_divider_reports_paths_in_the_cycle_of_the_wrapped_edge() -> R<()> {
    let verilog = fs::read_to_string(data("divider.v"))?;
    let text = fs::read_to_string(data("propagated.sdc"))?.replace(
        "-divide_by 2 [get_pins ffdiv/Q]",
        "-divide_by 2 -invert [get_pins ffdiv/Q]",
    );
    let report = analyze_text(&verilog, &text)?;
    assert_eq!(
        report
            .clocks
            .iter()
            .find(|c| c.name == "div2")
            .ok_or("no div2")?
            .waveform_ps,
        [100.0, 200.0]
    );
    // OpenSTA 3.1.0 uses the falling edge at 0 ps for the max path.
    assert_times(
        path(&report, "ffdiv/D", Analysis::Max)?,
        [95.010, 121.955, 26.945],
    );
    assert_times(
        path(&report, "ffdiv/D", Analysis::Min)?,
        [190.820, 137.058, 53.762],
    );
    Ok(())
}

#[test]
fn an_ideal_generated_clock_uses_its_stated_transition_at_registers() -> R<()> {
    let verilog = fs::read_to_string(data("divider.v"))?;
    let text = fs::read_to_string(data("ideal.sdc"))?;
    let report = analyze_text(
        &verilog,
        &format!("{text}\nset_clock_transition 21 [get_clocks div2]"),
    )?;
    // OpenSTA 3.1.0 uses the stated transition for both the launch and
    // capture registers in the divided domain.
    assert_times(
        path(&report, "ffg2/D", Analysis::Min)?,
        [53.26, 3.404, 49.856],
    );
    assert_times(
        path(&report, "ffg2/D", Analysis::Max)?,
        [57.18, 188.49, 131.31],
    );
    Ok(())
}

#[test]
fn rust_stated_latency_overrides_only_the_selected_bound_and_edge() -> R<()> {
    let library = design::library()?;
    let verilog = fs::read_to_string(data("divider.v"))?;
    let parsed = parse(&verilog)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let text = fs::read_to_string(data("propagated.sdc"))?;
    let mut constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    let baseline = sta::analyze(&netlist, &constraints)?;
    constraints
        .clocks
        .get_mut("div2")
        .and_then(|clock| clock.generated.as_mut())
        .ok_or("no div2")?
        .stated_latency
        .set(Some(sdc::Bound::Max), Some(sdc::Edge::Fall), 100.0);
    let result = sta::analyze(&netlist, &constraints)?;
    let native = TimingReport::from_sta("divider", &constraints, &result);
    let sdc = analyze_text(
        &verilog,
        &format!("{text}\nset_clock_latency -source -late -fall 100 [get_clocks div2]"),
    )?;
    assert_eq!(native.paths, sdc.paths);
    let setup = path(&native, "ffdiv/D", Analysis::Max)?;
    assert_eq!(
        setup
            .launch_reference
            .ok_or("no launch reference")?
            .latency_ps,
        100.0
    );
    let before = TimingReport::from_sta("divider", &constraints, &baseline);
    assert_eq!(
        path(&native, "ffdiv/D", Analysis::Min)?,
        path(&before, "ffdiv/D", Analysis::Min)?
    );
    assert_eq!(
        path(&native, "ffg2/D", Analysis::Max)?,
        path(&before, "ffg2/D", Analysis::Max)?
    );
    Ok(())
}

#[test]
fn rust_generated_terminals_outside_the_netlist_are_typed_errors() -> R<()> {
    let library = design::library()?;
    let verilog = fs::read_to_string(data("divider.v"))?;
    let parsed = parse(&verilog)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let clk = Terminal::Port(NetId(0));
    let din = Terminal::Port(NetId(1));
    for terminal in [
        Terminal::Port(NetId(usize::MAX)),
        Terminal::Pin {
            instance: usize::MAX,
            pin: 0,
        },
        Terminal::Pin {
            instance: 0,
            pin: usize::MAX,
        },
    ] {
        for (role, source, target) in [("-source", terminal, din), ("target", clk, terminal)] {
            let mut constraints = sdc::parse(MASTER, &netlist, &library)?;
            let mut clock = sdc::Clock::new("g", 0.0);
            clock.generated = Some(sdc::GeneratedClock {
                source,
                target,
                master: None,
                ratio: sdc::ClockRatio::Divide(2),
                invert: false,
                combinational: false,
            });
            constraints.create_clock(clock)?;
            assert_eq!(
                TimingConstraints::try_from(&constraints).unwrap_err(),
                SdcConversionError::InvalidGeneratedTerminal {
                    clock: "g".into(),
                    role,
                    terminal
                }
            );
        }
    }
    Ok(())
}

const MUX: &str = r"
    module top (clk, d, s, q);
      input clk, d, s;
      output q;
      wire short_path, stage, long_path, g;
      BUF short_buf (.A(clk), .Z(short_path));
      BUF long_buf1 (.A(clk), .Z(stage));
      BUF long_buf2 (.A(stage), .Z(long_path));
      MUX2 mux (.A(short_path), .B(long_path), .S(s), .Z(g));
      DFF capture (.CK(g), .D(d), .Q(q));
    endmodule
";

#[test]
fn a_generated_clock_keeps_its_master_when_a_case_value_switches_the_mux() -> R<()> {
    let verilog = include_str!("data/opensta/case_analysis/clock_mux.v");
    // OpenSTA 3.1.0 keeps the named master's waveform in both modes. Its
    // insertion delay reaches ff2/CK only when the mux selects that master.
    for (mode, min, max) in [
        (
            include_str!("data/opensta/case_analysis/clock_mux.select_fast.sdc"),
            [50.35, 3.37, 46.98],
            [553.53, 588.545, 35.015],
        ),
        (
            include_str!("data/opensta/case_analysis/clock_mux.select_slow.sdc"),
            [69.45, 45.57, 23.88],
            [372.63, 630.745, 258.115],
        ),
    ] {
        let text = format!(
            "{mode}\ncreate_generated_clock -name gen -source [get_pins mux/Z] \
             -master_clock slow -divide_by 2 [get_pins ff2/CK]\n\
             set_propagated_clock [get_clocks gen]"
        );
        let report = analyze_text(verilog, &text)?;
        let generated = report
            .clocks
            .iter()
            .find(|c| c.name == "gen")
            .ok_or("no gen clock")?;
        assert_eq!(generated.period_ps, 600.0);
        assert_eq!(generated.waveform_ps, [0.0, 300.0]);
        assert_times(path(&report, "ff2/D", Analysis::Min)?, min);
        assert_times(path(&report, "ff2/D", Analysis::Max)?, max);
    }
    Ok(())
}

#[test]
fn an_ideal_generated_clock_on_a_register_clock_pin_pays_its_network_latency() -> R<()> {
    let verilog = r"
        module top (clk, d, q);
          input clk, d;
          output q;
          DFF ff (.CK(clk), .D(d), .Q(q));
        endmodule
    ";
    for (latency, slack) in [(0, 10.0), (17, -7.0)] {
        let text = format!(
            "create_clock -name clk -period 100 [get_ports clk]\n\
             set_input_transition 0 [get_ports clk]\n\
             create_generated_clock -name g -source [get_ports clk] \
                 -divide_by 2 [get_pins ff/CK]\n\
             set_clock_latency {latency} [get_clocks g]\n\
             set_output_delay 65 -clock clk [get_ports q]\n"
        );
        let report = analyze_text(verilog, &text)?;
        let found = path(&report, "q", Analysis::Max)?;
        assert!(
            (found.arrival_ps - 25.0 - f64::from(latency)).abs() <= TOLERANCE_PS,
            "{found:?}"
        );
        assert!((found.slack_ps - slack).abs() <= TOLERANCE_PS, "{found:?}");
    }
    Ok(())
}

#[test]
fn a_false_path_through_a_master_branch_cuts_its_insertion_delay() -> R<()> {
    let text = "create_clock -name clk -period 100 [get_ports clk]\n\
                set_input_transition 20 [get_ports clk]\n\
                create_generated_clock -name g -source [get_ports clk] \
                    -divide_by 1 [get_pins mux/Z]\n\
                set_propagated_clock [get_clocks {clk g}]\n\
                set_output_delay 12 -clock clk [get_ports q]\n";
    for (extra, slack) in [
        ("", -5.275),
        ("set_false_path -through [get_pins mux/B]", 14.125),
    ] {
        let report = analyze_text(MUX, &format!("{text}{extra}"))?;
        let found = path(&report, "q", Analysis::Max)?;
        assert!(
            (found.slack_ps - slack).abs() <= TOLERANCE_PS,
            "{extra}: {found:?}"
        );
    }
    Ok(())
}

#[test]
fn a_reconverging_clock_keeps_the_worst_slew_of_its_branches() -> R<()> {
    let verilog = r"
        module top (clk, d, q);
          input clk, d;
          output q;
          wire a, stage, b, n, g;
          BUF a_buf (.A(clk), .Z(a));
          BUF b_buf1 (.A(clk), .Z(stage));
          BUF b_buf2 (.A(stage), .Z(b));
          NAND2 merge_gate (.A(a), .B(b), .ZN(n));
          INV invert (.A(n), .ZN(g));
          DFF capture (.CK(g), .D(d), .Q(q));
        endmodule
    ";
    let text = "create_clock -name clk -period 132 [get_ports clk]\n\
                set_input_transition 45 [get_ports clk]\n\
                set_load 15 [get_nets a]\n\
                set_propagated_clock [get_clocks clk]\n\
                set_output_delay 12 -clock clk [get_ports q]\n";
    let generated = "create_generated_clock -name g -source [get_ports clk] \
                     -divide_by 1 [get_pins invert/ZN]\n\
                     set_propagated_clock [get_clocks g]";
    // OpenSTA 3.1.0 gives the same slack with and without the generated clock.
    for extra in ["", generated] {
        let report = analyze_text(verilog, &format!("{text}{extra}"))?;
        let found = path(&report, "q", Analysis::Max)?;
        assert!(
            (found.slack_ps + 0.665).abs() <= TOLERANCE_PS,
            "{extra}: {found:?}"
        );
    }
    Ok(())
}

#[test]
fn a_disabled_source_pin_leaves_a_generated_clock_without_a_master() -> R<()> {
    let verilog = fs::read_to_string(data("divider.v"))?;
    let text = fs::read_to_string(data("propagated.sdc"))?;
    let error = analyze_text(
        &verilog,
        &format!("{text}\nset_disable_timing [get_pins ffdiv/CK]\n"),
    )
    .expect_err("div2 has no master");
    assert!(
        matches!(
            error.downcast_ref::<SdcConversionError>(),
            Some(SdcConversionError::MissingMaster { clock }) if clock == "div2"
        ),
        "{error}"
    );
    Ok(())
}

#[test]
fn a_clock_derate_scales_the_whole_insertion_delay() -> R<()> {
    let verilog = fs::read_to_string(data("divider.v"))?;
    let text = fs::read_to_string(data("propagated.sdc"))?;
    let report = analyze_text(
        &verilog,
        &format!(
            "{text}\nset_timing_derate -late -clock 1.2\nset_timing_derate -early -clock 0.8\n"
        ),
    )?;
    // OpenSTA 3.1.0, where the divider's clock-to-output delay in the source
    // latency of `div2` takes the factor of a clock path.
    let found = path(&report, "ffdiv/D", Analysis::Max)?;
    assert_times(found, [212.612, 227.275, 14.663]);
    Ok(())
}

#[test]
fn a_child_of_a_duty_adjusted_clock_keeps_the_exact_edge_spacing() -> R<()> {
    let verilog = fs::read_to_string(data("divider.v"))?;
    let parent = fs::read_to_string(data("duty_cycle.sdc"))?
        .replace("-period 100", "-period 200")
        .replace("-duty_cycle 25", "-duty_cycle 55");
    let child = |shifts: &str| {
        format!(
            "{parent}create_generated_clock -name kid -source [get_pins ffdiv/Q] \
             -edges {{1 2 4}} -edge_shift {{{shifts}}} [get_pins gbuf/Z]\n"
        )
    };
    // The parent's edges are at 5, 60 and 160 ps: a 1 ps child.
    let report = analyze_text(&verilog, &child("0 -54.5 -154"))?;
    assert_eq!(report.paths.len(), 18);
    let error = analyze_text(&verilog, &child("0 -55 -155")).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<SdcConversionError>(),
            Some(SdcConversionError::InvalidGeneratedWaveform { .. })
        ),
        "{error}"
    );
    Ok(())
}
