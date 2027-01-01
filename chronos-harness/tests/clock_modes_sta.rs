//! Two clocks on one port and two generated clocks on one pin, through
//! `chronos::sdc` and `chronos::sta`, against the oracle.
//!
//! The design is `tests/data/opensta/clock_modes/clock_modes.v`: one input
//! carries `mode_a` and `mode_b`, the output of a mux on its network carries
//! `ga` and `gb`, and a divider halves `ga` into `gd`. Each `.sdc` file beside
//! it is analyzed. The tests check both analyses of every endpoint within
//! 1e-4 ps, and the clock reconvergence pessimism each path is given back.
//! The OpenSTA 3.1.0 captures were made with
//!
//! ```text
//! OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- --raw \
//!     --top clock_modes --lib fixtures/chronos_test_stdcells.lib \
//!     --verilog <clock_modes.v> --sdc <case>.sdc
//! ```

mod common;

use common::live_oracle;
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

use chronos::netlist::{link, parse, NetId};
use chronos::sdc;
use chronos::sta::{self, AnalysisOptions, SdcConversionError, TimingConstraints, TimingResult};
use chronos_harness::design;
use chronos_harness::fixtures;
use chronos_harness::opensta::{diagnostic_records, parse_clock_limits, parse_path_groups, StaRun};
use chronos_harness::report::{Analysis, Clock, PathReport, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

const TOLERANCE_PS: f64 = 1e-4;

const CASES: [&str; 2] = ["clock_modes", "clock_modes.groups"];

fn data(file: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/opensta/clock_modes")
        .join(file)
}

fn analyze(case: &str) -> R<TimingReport> {
    let text = fs::read_to_string(data(&format!("{case}.sdc")))?;
    analyze_text(&text, &AnalysisOptions::default())
}

fn analyze_text(text: &str, options: &AnalysisOptions) -> R<TimingReport> {
    let source = fs::read_to_string(data("clock_modes.v"))?;
    let report = analyze_sources(&source, text, options)?;
    Ok(report.0)
}

fn analyze_sources(
    verilog: &str,
    text: &str,
    options: &AnalysisOptions,
) -> R<(TimingReport, TimingResult)> {
    let library = design::library()?;
    let parsed = parse(verilog)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(text, &netlist, &library)?)?;
    let result = sta::analyze_with_options(&netlist, &constraints, None, options)?;
    let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
    Ok((report, result))
}

/// Slack, arrival and required time by endpoint, analysis and the clock
/// the path is grouped under.
fn paths(report: &TimingReport) -> BTreeMap<String, [f64; 3]> {
    report
        .paths
        .iter()
        .map(|path| {
            (
                format!("{} {} {}", path.endpoint, path.clock, path.analysis),
                [path.slack_ps, path.arrival_ps, path.required_ps],
            )
        })
        .collect()
}

/// The signed clock reconvergence pessimism a path states, zero where it
/// states none.
fn credit(path: &PathReport) -> f64 {
    path.adjustments
        .iter()
        .filter(|term| term.label == "clock reconvergence pessimism")
        .map(|term| term.delay_ps)
        .sum()
}

/// Compare with a whole path of the winning clock, including both times
/// and the credit even when another clock has the same slack.
fn matches_path(ours: &PathReport, oracle: &PathReport) -> bool {
    ours.clock == oracle.clock
        && (ours.arrival_ps - oracle.arrival_ps).abs() <= TOLERANCE_PS
        && (ours.required_ps - oracle.required_ps).abs() <= TOLERANCE_PS
        && (ours.slack_ps - oracle.slack_ps).abs() <= TOLERANCE_PS
        && (credit(ours) - credit(oracle)).abs() <= TOLERANCE_PS
}

fn differences(case: &str, text: &str) -> R<Vec<String>> {
    let (oracle_clocks, oracle_paths) = parse_path_groups(text)?;
    let native = analyze(case)?;
    let mut found = Vec::new();
    let clocks = |clocks: &[Clock]| -> BTreeMap<String, (f64, Vec<f64>)> {
        clocks
            .iter()
            .map(|c| (c.name.clone(), (c.period_ps, c.waveform_ps.clone())))
            .collect()
    };
    // The raw reports print periods and waveforms to four decimal places.
    let (ours, theirs) = (clocks(&native.clocks), clocks(&oracle_clocks));
    if ours.keys().ne(theirs.keys())
        || ours.iter().zip(&theirs).any(|((_, a), (_, b))| {
            (a.0 - b.0).abs() > 0.00005
                || a.1.len() != b.1.len()
                || a.1.iter().zip(&b.1).any(|(a, b)| (a - b).abs() > 0.00005)
        })
    {
        found.push(format!("clocks: {ours:?} against {theirs:?}"));
    }
    let mut groups = BTreeMap::new();
    for path in &oracle_paths {
        groups
            .entry((path.endpoint.as_str(), path.analysis))
            .or_insert_with(Vec::new)
            .push(path);
    }
    let times = |p: &PathReport| (p.clock.clone(), p.arrival_ps, p.required_ps, p.slack_ps);
    for path in &native.paths {
        let key = (path.endpoint.as_str(), path.analysis);
        let Some(mut candidates) = groups.remove(&key) else {
            found.push(format!("unexpected {key:?}"));
            continue;
        };
        let worst = candidates
            .iter()
            .map(|p| p.slack_ps)
            .fold(f64::INFINITY, f64::min);
        candidates.retain(|p| p.slack_ps == worst);
        if !candidates.iter().any(|p| matches_path(path, p)) {
            let expected: Vec<_> = candidates.into_iter().map(times).collect();
            found.push(format!("{key:?}: {:?} against {expected:?}", times(path)));
        }
    }
    found.extend(groups.keys().map(|key| format!("missing {key:?}")));
    Ok(found)
}

#[test]
fn clock_modes_match_the_captured_oracle_reports() -> R<()> {
    let mut all = Vec::new();
    for case in CASES {
        let oracle = fs::read_to_string(data(&format!("{case}.txt")))?;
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
fn clock_modes_match_the_live_oracle() -> R<()> {
    let Some(sta) = live_oracle()? else {
        return Ok(());
    };
    let run = |case: &str| {
        StaRun::new("clock_modes")
            .liberty(fixtures::cells())
            .verilog(data("clock_modes.v"))
            .sdc(data(&format!("{case}.sdc")))
    };
    for case in CASES {
        let text = sta.report_raw(&run(case))?;
        for (kind, _, line) in diagnostic_records(&text) {
            assert_ne!(kind, "error", "{case}: {line}");
        }
        let found = differences(case, &text)?;
        assert!(found.is_empty(), "{case}: {found:#?}");
    }
    let widths = sta.clock_limits_raw(&run("clock_modes.widths").clock_limits())?;
    assert_eq!(
        parse_clock_limits(&widths),
        parse_clock_limits(&fs::read_to_string(data("clock_modes.widths.txt"))?)
    );
    Ok(())
}

/// `ga` reaches the mux output at 71.2 ps early and 79.35 ps late,
/// launches `ffb` and `ffc` and is a reference of the outputs they drive:
/// the 8.15 ps are given back once at `bout` and `cout`, off the hold
/// requirement and onto the setup requirement, as each capture states for
/// its own worst path. Without the groups the worst setup path is launched
/// by `gb` and captured by `ga`, which share that insertion path too.
#[test]
fn the_outputs_of_both_modes_give_back_the_shared_insertion() -> R<()> {
    for (case, analysis, slacks) in [
        ("clock_modes", Analysis::Min, [53.724, 52.224]),
        ("clock_modes", Analysis::Max, [-51.12, -49.62]),
        ("clock_modes.groups", Analysis::Min, [53.724, 52.224]),
        ("clock_modes.groups", Analysis::Max, [42.88, 44.38]),
    ] {
        let native = analyze(case)?;
        let (_, oracle) = parse_path_groups(&fs::read_to_string(data(&format!("{case}.txt")))?)?;
        let signed = match analysis {
            Analysis::Min => -8.15,
            Analysis::Max => 8.15,
        };
        for (endpoint, slack) in ["bout", "cout"].into_iter().zip(slacks) {
            let ours = path(&native, endpoint, analysis)?;
            assert_eq!(ours.clock, "ga", "{case} {endpoint} {analysis}");
            assert!(
                (ours.slack_ps - slack).abs() <= TOLERANCE_PS,
                "{case} {endpoint} {analysis}: {}",
                ours.slack_ps
            );
            assert!(
                (credit(ours) - signed).abs() <= TOLERANCE_PS,
                "{case} {endpoint} {analysis}: {:?}",
                ours.adjustments
            );
            // The credit is stated before the output delay.
            let labels: Vec<_> = ours.adjustments.iter().map(|t| t.label.as_str()).collect();
            assert_eq!(
                labels,
                ["clock reconvergence pessimism", "output external delay"],
                "{case} {endpoint} {analysis}"
            );
            let worst = oracle
                .iter()
                .filter(|p| p.endpoint == endpoint && p.analysis == analysis)
                .min_by(|a, b| a.slack_ps.total_cmp(&b.slack_ps))
                .ok_or("no oracle path")?;
            assert!(matches_path(ours, worst), "{case} {endpoint} {analysis}");
        }
    }
    Ok(())
}

/// Every path is grouped under one clock, and the groups tell the modes
/// apart: dropping either mode of a target would take its paths away.
#[test]
fn each_mode_times_its_own_paths() -> R<()> {
    let report = analyze("clock_modes")?;
    let cut = analyze("clock_modes.groups")?;
    // mode_b wins setup at pout only with the groups. Its hold tie at
    // ffq/D in the open design can go to either primary clock.
    for clock in ["mode_a", "mode_b", "ga", "gb", "gd"] {
        assert!(
            report
                .paths
                .iter()
                .chain(&cut.paths)
                .any(|p| p.clock == clock),
            "{clock}"
        );
    }
    // The register on the divider is clocked by gd alone, and the output
    // it drives is checked against gd: the half of ga, 200 ps.
    let clock = |name: &str| {
        report
            .clocks
            .iter()
            .find(|clock| clock.name == name)
            .map(|clock| clock.period_ps)
            .ok_or_else(|| format!("no clock {name}"))
    };
    assert_eq!(clock("mode_a")?, 100.0);
    assert_eq!(clock("mode_b")?, 60.0);
    assert_eq!(clock("ga")?, 100.0);
    assert_eq!(clock("gb")?, 120.0);
    assert_eq!(clock("gd")?, 200.0);
    Ok(())
}

fn path<'a>(report: &'a TimingReport, endpoint: &str, analysis: Analysis) -> R<&'a PathReport> {
    report
        .paths
        .iter()
        .find(|p| p.endpoint == endpoint && p.analysis == analysis)
        .ok_or_else(|| format!("missing {analysis} path to {endpoint}").into())
}

/// The launch edge distinguishes modes even when both paths start on the
/// same register. The setup paths below change when the groups cut crossings.
#[test]
fn exclusive_groups_cut_what_crosses_them_and_keep_the_rest() -> R<()> {
    let open = analyze("clock_modes")?;
    let cut = analyze("clock_modes.groups")?;
    for (report, endpoint, launch_edge, capture, slack) in [
        // Physical exclusion cuts mode_b -> mode_a, keeping mode_b -> mode_b.
        (&open, "pout", 190.0, "mode_a", -73.0),
        (&cut, "pout", 10.0, "mode_b", -22.0),
        // Logical exclusion cuts gb -> ga and gb -> gd. Both ga -> ga
        // and ga -> gd remain timed.
        (&open, "ffb/D", 490.0, "ga", -38.35),
        (&cut, "ffb/D", 0.0, "ga", 55.65),
        (&open, "ffd/D", 370.0, "gd", -97.7),
        (&cut, "ffd/D", 100.0, "gd", -23.7),
    ] {
        let setup = path(report, endpoint, Analysis::Max)?;
        let launch = setup.launch_reference.as_ref().ok_or("missing launch")?;
        assert_eq!(launch.edge_ps, launch_edge, "{endpoint}");
        assert_eq!(setup.clock, capture, "{endpoint}");
        assert!(
            (setup.slack_ps - slack).abs() <= TOLERANCE_PS,
            "{endpoint}: {}",
            setup.slack_ps
        );
    }
    for endpoint in ["ffq/D", "ffc/D"] {
        let before = path(&open, endpoint, Analysis::Min)?;
        let after = path(&cut, endpoint, Analysis::Min)?;
        assert_eq!(before.slack_ps, after.slack_ps, "{endpoint}");
    }
    Ok(())
}

/// OpenSTA 3.1.0 on clock_modes.groups.sdc, varying only ga's options.
/// A rise through the buffer and a fall through the inverter can both
/// drive the mux output high. Slack alone can hide the branch selected.
#[test]
fn combinational_insertion_selects_master_edges_before_reconvergence() -> R<()> {
    let text = fs::read_to_string(data("clock_modes.groups.sdc"))?;
    for (flags, arrival, required, slack, credit) in [
        ("-combinational", 103.7, 159.35, 55.65, 0.0),
        ("-combinational -divide_by 1", 103.7, 159.35, 55.65, 0.0),
        ("-combinational -invert", 161.85, 217.5, 55.65, 0.0),
        ("-combinational -edges {2 3 4}", 161.85, 217.5, 55.65, 0.0),
        ("-combinational -multiply_by 2", 111.85, 117.5, 5.65, 8.15),
    ] {
        let sdc = text.replace("-divide_by 1", flags);
        for clock_reconvergence in [true, false] {
            let report = analyze_text(
                &sdc,
                &AnalysisOptions {
                    clock_reconvergence,
                    ..AnalysisOptions::default()
                },
            )?;
            let setup = path(&report, "ffb/D", Analysis::Max)?;
            let removed = if clock_reconvergence { 0.0 } else { credit };
            assert_eq!(setup.clock, "ga", "{flags}");
            for (found, expected) in [
                (setup.arrival_ps, arrival),
                (setup.required_ps, required - removed),
                (setup.slack_ps, slack - removed),
            ] {
                assert!(
                    (found - expected).abs() <= TOLERANCE_PS,
                    "{flags}, clock_reconvergence={clock_reconvergence}: {found} vs {expected}"
                );
            }
        }
    }
    Ok(())
}

/// OpenSTA 3.1.0 uses the fall at 0 ps for I/O delays even though ga's
/// reported waveform is {50 100}. Shifting both times leaves slack unchanged.
#[test]
fn falling_io_references_use_the_wrapped_generated_edge() -> R<()> {
    let text = fs::read_to_string(data("clock_modes.groups.sdc"))?;
    for flags in ["-combinational -invert", "-combinational -edges {2 3 4}"] {
        let sdc = format!(
            "{}\nset_input_delay 10 -clock ga -clock_fall [get_ports din]\n\
             set_output_delay 6 -clock ga -clock_fall [get_ports bout]",
            text.replace("-divide_by 1", flags)
        );
        let report = analyze_text(
            &sdc,
            &AnalysisOptions {
                clock_reconvergence: false,
                ..AnalysisOptions::default()
            },
        )?;
        for (endpoint, analysis, arrival, required) in [
            ("ffa/D", Analysis::Max, 78.875, 116.35),
            ("bout", Analysis::Min, 177.074, 62.875),
        ] {
            let check = path(&report, endpoint, analysis)?;
            assert_eq!(check.clock, "ga");
            assert!(
                (check.arrival_ps - arrival).abs() <= TOLERANCE_PS,
                "{flags} {endpoint}"
            );
            assert!(
                (check.required_ps - required).abs() <= TOLERANCE_PS,
                "{flags} {endpoint}"
            );
        }
    }
    Ok(())
}

/// Only clk leads to the mux. A generated clock starting at its own
/// -source must see both branches of clk even when din is listed first.
#[test]
fn insertion_at_the_source_pin_is_independent_of_master_port_order() -> R<()> {
    for ports in ["clk din", "din clk"] {
        let text = format!(
            "create_clock -name m -period 100 [get_ports {{{ports}}}]\n\
             set_input_transition 20 [get_ports {{clk din sel}}]\n\
             set_input_delay 0 -clock m [get_ports sel]\n\
             create_generated_clock -name ga -source [get_pins ckmux/Z] -master_clock m \
                 -divide_by 1 [get_pins ckmux/Z]\n\
             create_generated_clock -name gd -source [get_pins ffa/CK] -master_clock ga \
                 -divide_by 2 [get_pins ffdiv/Q]\n\
             set_propagated_clock [all_clocks]\n\
             set_output_delay 6 -clock m [get_ports bout]"
        );
        let report = analyze_text(&text, &AnalysisOptions::default())?;
        for (analysis, latency, arrival, slack) in [
            (Analysis::Min, 71.2, 118.924, 124.924),
            (Analysis::Max, 79.35, 130.47, -36.47),
        ] {
            let path = path(&report, "bout", analysis)?;
            let launch = path.launch_reference.as_ref().ok_or("missing launch")?;
            assert!(
                (launch.latency_ps - latency).abs() <= TOLERANCE_PS,
                "{ports} {analysis}: {launch:?}"
            );
            assert!(
                (path.arrival_ps - arrival).abs() <= TOLERANCE_PS,
                "{ports} {analysis}: {}",
                path.arrival_ps
            );
            assert!(
                (path.slack_ps - slack).abs() <= TOLERANCE_PS,
                "{ports} {analysis}: {}",
                path.slack_ps
            );
        }
    }
    Ok(())
}

/// A pulse width stated for one clock is checked against that clock alone
/// where both reach the same pin.
#[test]
fn a_pulse_width_of_one_clock_applies_to_its_pulses_at_a_common_pin() -> R<()> {
    let oracle = parse_clock_limits(&fs::read_to_string(data("clock_modes.widths.txt"))?);
    assert_eq!(oracle.len(), 4);
    let (_, result) = analyze_sources(
        &fs::read_to_string(data("clock_modes.v"))?,
        &fs::read_to_string(data("clock_modes.widths.sdc"))?,
        &AnalysisOptions::default(),
    )?;
    let ours = result
        .clock_limits
        .checks
        .iter()
        .map(|check| (check.pin.clone(), check.clock.clone(), check.slack))
        .collect::<Vec<_>>();
    let theirs = oracle
        .iter()
        .map(|limit| (limit.pin.clone(), limit.slack_ps))
        .collect::<Vec<_>>();
    // Both clocks reach every register on the input network: the width at
    // ffp/CK is checked against each limit, 55 over the 50 ps pulse of
    // mode_a and 40 over the 30 ps pulse of mode_b.
    let by_clock = |clock: &str| {
        ours.iter()
            .find(|(pin, at, _)| pin == "ffp/CK" && at == clock)
            .map(|(_, _, slack)| *slack)
            .expect(clock)
    };
    assert_eq!(by_clock("mode_a"), -5.0);
    assert_eq!(by_clock("mode_b"), -10.0);
    let ours = ours
        .iter()
        .map(|(pin, _, slack)| (pin.clone(), *slack))
        .collect::<Vec<_>>();
    for (pin, slack) in &theirs {
        assert!(
            ours.iter()
                .any(|(at, found)| at == pin && (found - slack).abs() <= TOLERANCE_PS),
            "the oracle's {pin} {slack} among {ours:?}"
        );
    }
    Ok(())
}

/// The oracle's own `write_sdc` of the constraints reads back to the same
/// clocks and timing, with its `-add`, `[get_clocks {...}]` and `-group`
/// forms.
#[test]
fn the_written_sdc_of_the_oracle_reads_back_the_same() -> R<()> {
    let written = fs::read_to_string(data("clock_modes.exported.sdc"))?;
    let original = analyze("clock_modes")?;
    let again = analyze_text(&written, &AnalysisOptions::default())?;
    assert_eq!(again.clocks, original.clocks);
    assert_eq!(paths(&again), paths(&original));
    let cut = analyze("clock_modes.groups")?;
    let cut_again = analyze_text(
        &format!("{written}\nset_clock_groups -physically_exclusive -group mode_a -group mode_b\nset_clock_groups -logically_exclusive -group {{ga gd}} -group gb"),
        &AnalysisOptions::default(),
    )?;
    assert_eq!(paths(&cut_again), paths(&cut));
    Ok(())
}

const MODES: &str = "create_clock -name mode_a -period 100 [get_ports clk]\n\
                     create_clock -name mode_b -period 60 -add [get_ports clk]\n\
                     set_input_transition 20 [get_ports {clk din sel}]\n\
                     set_input_delay 0 -clock mode_a [get_ports sel]\n";

/// What the SDC reader and the conversion make of `sdc` on the netlist:
/// the clocks by name, or the message of the error.
fn clocks_of(verilog: &str, sdc: &str) -> R<Result<BTreeMap<String, f64>, String>> {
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
                .map(|(name, clock)| (name, clock.period))
                .collect()
        })
        .map_err(|error| error.to_string()))
}

fn modes(commands: &str) -> R<Result<BTreeMap<String, f64>, String>> {
    let verilog = fs::read_to_string(data("clock_modes.v"))?;
    clocks_of(&verilog, &format!("{MODES}{commands}\n"))
}

const GA: &str = "create_generated_clock -name ga -source [get_pins ckmux/Z] -master_clock mode_a";

/// The later definition replaces the earlier one on a shared target unless
/// it adds, and a clock left with no target goes.
#[test]
fn a_later_clock_replaces_the_earlier_on_its_target_unless_it_adds() -> R<()> {
    let verilog = fs::read_to_string(data("clock_modes.v"))?;
    let library = design::library()?;
    let parsed = parse(&verilog)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let clock = |sdc: &sdc::Constraints<'_>, name: &str| {
        sdc.clock(name)
            .map(|clock| (clock.period, clock.sources.clone()))
    };
    let port = |name: &str| {
        NetId(
            netlist
                .nets
                .iter()
                .position(|bit| bit.name == name)
                .unwrap(),
        )
    };

    // Two names on one port coexist with -add, and the earlier is kept.
    let both = sdc::parse(
        &format!("{MODES}set_input_delay 3 -clock mode_a [get_ports din]\n"),
        &netlist,
        &library,
    )?;
    assert_eq!(both.clocks.len(), 2);
    assert_eq!(clock(&both, "mode_a"), Some((100.0, vec![port("clk")])));
    assert_eq!(clock(&both, "mode_b"), Some((60.0, vec![port("clk")])));

    // Without -add the later replaces the earlier on the port, and the
    // earlier goes with the delay naming it.
    let replaced = sdc::parse(
        "create_clock -name mode_a -period 100 [get_ports clk]\n\
         set_input_delay 3 -clock mode_a [get_ports din]\n\
         create_clock -name mode_b -period 60 [get_ports clk]\n\
         set_input_transition 20 [get_ports {clk din sel}]\n\
         set_input_delay 0 -clock mode_b [get_ports sel]\n",
        &netlist,
        &library,
    )?;
    assert_eq!(replaced.clocks.len(), 1);
    assert_eq!(clock(&replaced, "mode_b"), Some((60.0, vec![port("clk")])));
    assert!(replaced.port(port("din")).unwrap().input_delay.is_empty());

    // A clock that keeps another port stays: partial overlap.
    let partial = sdc::parse(
        "create_clock -name mode_a -period 100 [get_ports {clk din}]\n\
         create_clock -name mode_b -period 60 [get_ports clk]\n\
         set_input_transition 20 [get_ports {clk din sel}]\n\
         set_input_delay 0 -clock mode_b [get_ports sel]\n",
        &netlist,
        &library,
    )?;
    assert_eq!(partial.clocks.len(), 2);
    assert_eq!(clock(&partial, "mode_a"), Some((100.0, vec![port("din")])));
    assert_eq!(clock(&partial, "mode_b"), Some((60.0, vec![port("clk")])));

    // A same-name redefinition updates the one clock and keeps what was
    // stated on it; the delay naming it survives.
    let again = sdc::parse(
        "create_clock -name mode_a -period 100 [get_ports clk]\n\
         set_input_delay 3 -clock mode_a [get_ports din]\n\
         set_clock_latency -source 7 [get_clocks mode_a]\n\
         set_propagated_clock [get_clocks mode_a]\n\
         create_clock -name mode_a -period 80 -waveform {5 45} [get_ports clk]\n\
         set_input_transition 20 [get_ports {clk din sel}]\n\
         set_input_delay 0 -clock mode_a [get_ports sel]\n",
        &netlist,
        &library,
    )?;
    assert_eq!(again.clocks.len(), 1);
    let clock = again.clock("mode_a").unwrap();
    assert_eq!((clock.period, clock.waveform), (80.0, [5.0, 45.0]));
    assert!(clock.propagated);
    assert_eq!(clock.latency.source.0.max.unwrap().rise, Some(7.0));
    assert_eq!(again.port(port("din")).unwrap().input_delay.len(), 1);
    let timing = TimingConstraints::try_from(&again).map_err(|e| e.to_string())?;
    assert_eq!(timing.clocks["mode_a"].period, 80.0);
    Ok(())
}

/// Two generated clocks on one pin coexist with `-add`; without it the later
/// replaces the earlier there, and the masters are told apart as before.
#[test]
fn generated_clocks_share_a_pin_with_add_and_keep_their_masters() -> R<()> {
    let both = modes(&format!(
        "{GA} -divide_by 1 [get_pins ckmux/Z]\n\
         create_generated_clock -name gb -add -source [get_pins ckmux/Z] -master_clock mode_b \
             -divide_by 2 [get_pins ckmux/Z]\n\
         create_generated_clock -name gd -source [get_pins ffa/CK] -master_clock ga -divide_by 2 \
             [get_pins ffdiv/Q]\n\
         set_input_delay 0 -clock mode_a [get_ports din]"
    ))??;
    assert_eq!(both.len(), 5);
    assert_eq!(both["ga"], 100.0);
    assert_eq!(both["gb"], 120.0);
    assert_eq!(both["gd"], 200.0);

    // Without -add on the second, ga is replaced on the pin by gb and is
    // gone: the clock a later command names is no longer there.
    let replaced = modes(&format!(
        "{GA} -divide_by 1 [get_pins ckmux/Z]\n\
         create_generated_clock -name gb -source [get_pins ckmux/Z] -master_clock mode_b \
             -divide_by 2 [get_pins ckmux/Z]\n\
         create_generated_clock -name gd -source [get_pins ffa/CK] -master_clock ga -divide_by 2 \
             [get_pins ffdiv/Q]\n\
         set_input_delay 0 -clock mode_a [get_ports din]"
    ))?
    .expect_err("ga is replaced");
    assert!(replaced.contains("no clock \"ga\""), "{replaced}");
    let replaced = modes(&format!(
        "{GA} -divide_by 1 [get_pins ckmux/Z]\n\
         create_generated_clock -name gb -source [get_pins ckmux/Z] -master_clock mode_b \
             -divide_by 2 [get_pins ckmux/Z]\n\
         create_generated_clock -name gd -source [get_pins ffa/CK] -master_clock gb -divide_by 2 \
             [get_pins ffdiv/Q]\n\
         set_input_delay 0 -clock mode_a [get_ports din]"
    ))??;
    assert_eq!(replaced.len(), 4);
    assert!(!replaced.contains_key("ga"));
    assert_eq!(replaced["gd"], 240.0);

    // Both primary clocks reach the mux output: without -master_clock the
    // master is ambiguous, and a named master that cannot reach is missing.
    let ambiguous = modes(&format!(
        "{GA} -divide_by 1 [get_pins ckmux/Z]\n\
         create_generated_clock -name gb -add -source [get_pins ckmux/Z] -divide_by 2 \
             [get_pins ckmux/Z]"
    ))?
    .expect_err("-add needs -master_clock");
    assert!(ambiguous.contains("-master_clock with -add"), "{ambiguous}");
    Ok(())
}

#[test]
fn the_ambiguous_and_missing_masters_are_reported_as_before() -> R<()> {
    let verilog = fs::read_to_string(data("clock_modes.v"))?;
    let library = design::library()?;
    let parsed = parse(&verilog)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let sdc = sdc::parse(
        &format!(
            "{MODES}create_generated_clock -name gb -source [get_pins ckmux/Z] -divide_by 2 \
                 [get_pins ckmux/Z]"
        ),
        &netlist,
        &library,
    )?;
    assert_eq!(
        TimingConstraints::try_from(&sdc),
        Err(SdcConversionError::AmbiguousMaster {
            clock: "gb".into(),
            masters: vec!["mode_a".into(), "mode_b".into()]
        })
    );
    // A master that cannot reach the source: gd is generated on ffdiv/Q
    // and started at the output register, so mode_a no longer reaches there.
    let sdc = sdc::parse(
        &format!(
            "{MODES}{GA} -divide_by 1 [get_pins ckmux/Z]\n\
             create_generated_clock -name gb -add -source [get_pins ckmux/Z] -master_clock mode_b \
                 -divide_by 2 [get_pins ckmux/Z]\n\
             create_generated_clock -name gd -source [get_pins ffa/CK] -master_clock ga -divide_by 2 \
                 [get_pins ffdiv/Q]\n\
             create_generated_clock -name lost -source [get_pins up/Z] -master_clock mode_a \
                 -divide_by 1 [get_pins ub/Z]"
        ),
        &netlist,
        &library,
    )?;
    assert_eq!(
        TimingConstraints::try_from(&sdc),
        Err(SdcConversionError::MissingMaster {
            clock: "lost".into()
        })
    );
    Ok(())
}
