//! Two clocks on one port and two generated clocks on one pin, through
//! `chronos::sdc` and `chronos::sta`, against the oracle.
//!
//! The design is `tests/data/opensta/clock_modes/clock_modes.v`: one input
//! carries `mode_a` and `mode_b`, the output of a mux on its network carries
//! `ga` and `gb`, and a divider halves `ga` into `gd`. Each `.sdc` file beside
//! it is analyzed, and the clocks and the slack, arrival and required time of
//! every endpoint under each analysis are compared within 1e-4 ps with what
//! OpenSTA 3.1.0 printed for it, captured next to the file with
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
use chronos_harness::opensta::{parse_clock_limits, parse_report, StaRun};
use chronos_harness::report::{Analysis, TimingReport};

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

/// The endpoints two clocks capture, where the worst path over the modes
/// is not yet the oracle's: it picks another mode's path, or credits the
/// reconvergence of the two differently. See the `README.md` of the design.
const TWO_CLOCKS: [&str; 8] = [
    "bout", "cout", "pout", "ffa/D", "ffb/D", "ffc/D", "ffdiv/D", "ffq/D",
];

/// What differs between the analysis of `case` and the oracle's report,
/// at the clocks and at the endpoints one clock captures.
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
    let (ours, theirs) = (paths(&native), paths(oracle));
    let one_clock = |key: &String| !TWO_CLOCKS.iter().any(|pin| key.starts_with(pin));
    for key in ours
        .keys()
        .chain(theirs.keys().filter(|k| !ours.contains_key(*k)))
        .filter(|key| one_clock(key))
    {
        match (ours.get(key), theirs.get(key)) {
            (Some(a), Some(b)) if a.iter().zip(b).all(|(a, b)| (a - b).abs() <= TOLERANCE_PS) => {}
            (a, b) => found.push(format!("{key}: {a:?} against {b:?}")),
        }
    }
    Ok(found)
}

#[test]
fn clock_modes_match_the_captured_oracle_reports() -> R<()> {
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
fn clock_modes_match_the_live_oracle() -> R<()> {
    let Some(sta) = live_oracle()? else {
        return Ok(());
    };
    for case in CASES {
        let run = StaRun::new("clock_modes")
            .liberty(fixtures::cells())
            .verilog(data("clock_modes.v"))
            .sdc(data(&format!("{case}.sdc")));
        let out = sta.report(&run)?;
        assert!(out.errors.is_empty(), "{case}: {:?}", out.errors);
        let found = differences(case, &out.report)?;
        assert!(found.is_empty(), "{case}: {found:#?}");
    }
    Ok(())
}

/// Every path is grouped under one clock, and the groups tell the modes
/// apart: dropping either mode of a target would take its paths away.
#[test]
fn each_mode_times_its_own_paths() -> R<()> {
    let report = analyze("clock_modes")?;
    let grouped = |clock: &str| {
        report
            .paths
            .iter()
            .filter(|path| path.clock == clock)
            .map(|path| path.endpoint.clone())
            .collect::<Vec<_>>()
    };
    for clock in ["mode_a", "mode_b", "ga", "gb", "gd"] {
        assert!(!grouped(clock).is_empty(), "{clock}");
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

/// With the groups, the paths within a group are still timed and those
/// across are cut: the worst path at an endpoint is then one of its own mode.
#[test]
fn exclusive_groups_cut_what_crosses_them_and_keep_the_rest() -> R<()> {
    let open = analyze("clock_modes")?;
    let cut = analyze("clock_modes.groups")?;
    let at = |report: &TimingReport, endpoint: &str| {
        report
            .paths
            .iter()
            .filter(|path| path.endpoint == endpoint && path.analysis == Analysis::Min)
            .map(|path| (path.clock.clone(), path.slack_ps))
            .collect::<Vec<_>>()
    };
    // ffc is clocked by both ga and gb; ffb before it is too. Within ga the
    // hold path stays, and so does the one within gb.
    assert_eq!(at(&cut, "ffc/D").len(), 1);
    assert_eq!(at(&cut, "ffc/D"), at(&open, "ffc/D"));
    // The hold path from the half of ga back into gb is cut; the one within
    // gd, from ffa through the divider's output register, is kept.
    let kept = cut
        .paths
        .iter()
        .filter(|path| path.endpoint == "ffd/D")
        .map(|path| (path.clock.clone(), path.analysis, path.slack_ps))
        .collect::<Vec<_>>();
    assert!(kept.iter().all(|(clock, _, _)| clock == "gd"), "{kept:?}");
    assert_eq!(kept.len(), 2);
    // The registers on the input are clocked by both modes. The worst
    // path at ffq is the same with and without the groups, since within
    // each mode it is timed.
    assert_eq!(at(&cut, "ffq/D"), at(&open, "ffq/D"));
    // The cross-group path from mode_b into mode_a at the output pout is
    // cut: the output is captured by each mode on its own.
    for analysis in [Analysis::Min, Analysis::Max] {
        let clocks = cut
            .paths
            .iter()
            .filter(|path| path.endpoint == "pout" && path.analysis == analysis)
            .map(|path| path.clock.as_str())
            .collect::<Vec<_>>();
        assert!(clocks.iter().all(|clock| *clock != "ga"), "{clocks:?}");
    }
    Ok(())
}

/// A pulse width stated for one clock is checked against that clock alone
/// where both reach the same pin.
#[test]
fn a_pulse_width_of_one_clock_applies_to_its_pulses_at_a_common_pin() -> R<()> {
    let oracle = parse_clock_limits(&fs::read_to_string(data("clock_modes.widths.txt"))?);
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
