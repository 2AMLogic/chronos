//! The clock reconvergence pessimism an input delay gives back, through
//! `chronos::sdc` and `chronos::sta`, against the oracle.
//!
//! An input delay that counts from a propagated generated clock has a clock
//! path of its own: the master's insertion path to the pin the generated
//! clock starts at, which reaches the clock pins that clock captures on too.
//! The early launch and the late capture then pay the same pins apart, and
//! the lesser spread at the last pin they share is given back before the
//! check. A primary, a virtual or an ideal generated reference has no such
//! path and is given nothing. Each `.sdc` file under
//! `tests/data/opensta/input_reconvergence/` is analyzed and every endpoint
//! compared under both analyses, within 1e-4 ps, with what OpenSTA 3.1.0
//! printed for it, captured next to the file with
//!
//! ```text
//! OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- --raw \
//!     --top <module> --lib fixtures/chronos_test_stdcells.lib \
//!     --verilog <design.v> --sdc <case>.sdc [--no-crpr]
//! ```

mod common;

use common::live_oracle;
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

use chronos::liberty::{self, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, Adjustment, AnalysisOptions, TimingConstraints, TimingResult};
use chronos_harness::fixtures;
use chronos_harness::opensta::{diagnostic_records, parse_path_groups, StaRun};
use chronos_harness::report::{Analysis, PathReport, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

const TOLERANCE_PS: f64 = 1e-4;

const CREDIT: &str = "clock reconvergence pessimism";

/// The constraint cases: each with the module it times.
const CASES: [(&str, &str); 8] = [
    ("mux", "clock_modes"),
    ("mux.competing", "clock_modes"),
    ("mux.primary", "clock_modes"),
    ("mux.ideal", "clock_modes"),
    ("mux.virtual", "clock_modes"),
    ("mux.fall", "clock_modes"),
    ("two_ports", "top"),
    ("driven_clock", "driven_clock"),
];

/// The cases captured a second time with the oracle's credit switched
/// off, as `<case>.no_crpr.txt`.
const WITHOUT_CREDIT: [&str; 2] = ["mux", "mux.competing"];

/// The library hold and setup time of `ffa/D` in `clock_modes`.
const HOLD: Adjustment = Adjustment::Hold(5.0);
const SETUP: Adjustment = Adjustment::Setup(13.0);

fn data(file: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/opensta/input_reconvergence")
        .join(file)
}

fn verilog(top: &str) -> R<PathBuf> {
    Ok(match top {
        "clock_modes" => data("../clock_modes/clock_modes.v"),
        "top" => data("../clock_tree/mux_shared.v"),
        "driven_clock" => data("driven_clock.v"),
        _ => return Err(format!("no design {top}").into()),
    })
}

fn top_of(case: &str) -> R<&'static str> {
    CASES
        .iter()
        .find(|(name, _)| *name == case)
        .map(|(_, top)| *top)
        .ok_or_else(|| format!("no case {case}").into())
}

fn options(clock_reconvergence: bool) -> AnalysisOptions {
    AnalysisOptions {
        clock_reconvergence,
        ..AnalysisOptions::default()
    }
}

fn analyze(case: &str, clock_reconvergence: bool) -> R<(TimingReport, TimingResult)> {
    let text = fs::read_to_string(data(&format!("{case}.sdc")))?;
    let source = fs::read_to_string(verilog(top_of(case)?)?)?;
    analyze_design(&source, &text, clock_reconvergence)
}

fn analyze_design(
    source: &str,
    text: &str,
    clock_reconvergence: bool,
) -> R<(TimingReport, TimingResult)> {
    let library = Library::from_ast(&liberty::parse(&fs::read_to_string(fixtures::cells())?)?)?;
    let parsed = parse(source)?;
    let netlist = link(&parsed.modules[0], &library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(text, &netlist, &library)?)?;
    let result =
        sta::analyze_with_options(&netlist, &constraints, None, &options(clock_reconvergence))?;
    let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
    Ok((report, result))
}

/// The signed credit a reported path states, zero where it states none.
fn credit(path: &PathReport) -> f64 {
    path.adjustments
        .iter()
        .filter(|term| term.label == CREDIT)
        .map(|term| term.delay_ps)
        .sum()
}

fn near(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= TOLERANCE_PS
}

fn assert_spread(report: &TimingReport, endpoint: &str, spread: f64) -> R<()> {
    for (analysis, signed) in [(Analysis::Min, -spread), (Analysis::Max, spread)] {
        let path = reported(report, endpoint, analysis)?;
        assert!(
            near(credit(path), signed),
            "{endpoint} {analysis}: {path:?}"
        );
    }
    Ok(())
}

/// What differs between the analysis of `case` and the oracle's report
/// `text`. The oracle reports the worst path of each clock group, and the
/// analysis one path for each endpoint and analysis: it is compared with
/// the worst of the oracle's paths there, by clock, arrival, required time,
/// slack and the credit given back.
fn differences(case: &str, text: &str, clock_reconvergence: bool) -> R<Vec<String>> {
    let (_, oracle) = parse_path_groups(text)?;
    let (native, _) = analyze(case, clock_reconvergence)?;
    let mut groups: BTreeMap<_, Vec<&PathReport>> = BTreeMap::new();
    for path in &oracle {
        groups
            .entry((path.endpoint.as_str(), path.analysis))
            .or_default()
            .push(path);
    }
    let times = |p: &PathReport| {
        (
            p.clock.clone(),
            p.arrival_ps,
            p.required_ps,
            p.slack_ps,
            credit(p),
        )
    };
    let mut found = Vec::new();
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
        let agrees = |p: &&PathReport| {
            p.clock == path.clock
                && near(path.arrival_ps, p.arrival_ps)
                && near(path.required_ps, p.required_ps)
                && near(path.slack_ps, p.slack_ps)
                && near(credit(path), credit(p))
        };
        if !candidates.iter().any(agrees) {
            let expected: Vec<_> = candidates.into_iter().map(times).collect();
            found.push(format!("{key:?}: {:?} against {expected:?}", times(path)));
        }
    }
    found.extend(groups.keys().map(|key| format!("missing {key:?}")));
    Ok(found)
}

#[test]
fn input_credit_matches_the_captured_oracle_reports() -> R<()> {
    let mut all = Vec::new();
    let mut compare = |case: &str, file: String, credit: bool| -> R<()> {
        let oracle = fs::read_to_string(data(&file))?;
        all.extend(
            differences(case, &oracle, credit)?
                .into_iter()
                .map(|difference| format!("{file}: {difference}")),
        );
        Ok(())
    };
    for (case, _) in CASES {
        compare(case, format!("{case}.txt"), true)?;
    }
    for case in WITHOUT_CREDIT {
        compare(case, format!("{case}.no_crpr.txt"), false)?;
    }
    assert!(all.is_empty(), "{}", all.join("\n"));
    Ok(())
}

#[test]
fn input_credit_matches_the_live_oracle() -> R<()> {
    let Some(sta) = live_oracle()? else {
        return Ok(());
    };
    let run = |case: &str| -> R<StaRun> {
        let top = top_of(case)?;
        Ok(StaRun::new(top)
            .liberty(fixtures::cells())
            .verilog(verilog(top)?)
            .sdc(data(&format!("{case}.sdc"))))
    };
    let runs = CASES
        .iter()
        .map(|(case, _)| (*case, true))
        .chain(WITHOUT_CREDIT.map(|case| (case, false)));
    for (case, credit) in runs {
        let run = if credit {
            run(case)?
        } else {
            run(case)?.without_crpr()
        };
        let text = sta.report_raw(&run)?;
        for (kind, _, line) in diagnostic_records(&text) {
            assert_ne!(kind, "error", "{case}: {line}");
        }
        let found = differences(case, &text, credit)?;
        assert!(found.is_empty(), "{case}, credit {credit}: {found:#?}");
    }
    Ok(())
}

fn reported<'a>(report: &'a TimingReport, endpoint: &str, analysis: Analysis) -> R<&'a PathReport> {
    report
        .paths
        .iter()
        .find(|p| p.endpoint == endpoint && p.analysis == analysis)
        .ok_or_else(|| format!("missing {analysis} path to {endpoint}").into())
}

fn timed<'a>(result: &'a TimingResult, endpoint: &str, analysis: Analysis) -> R<&'a sta::Path> {
    let analysis = match analysis {
        Analysis::Min => sta::Analysis::Min,
        Analysis::Max => sta::Analysis::Max,
    };
    result
        .paths
        .iter()
        .find(|p| p.endpoint == endpoint && p.analysis == analysis)
        .ok_or_else(|| format!("missing {analysis} path to {endpoint}").into())
}

/// The clock, arrival, required time and slack of a reported path.
#[track_caller]
fn assert_path(path: &PathReport, clock: &str, [arrival, required, slack]: [f64; 3]) {
    assert_eq!(path.clock, clock, "{} {}", path.endpoint, path.analysis);
    for (found, expected) in [
        (path.arrival_ps, arrival),
        (path.required_ps, required),
        (path.slack_ps, slack),
    ] {
        assert!(
            near(found, expected),
            "{} {}: {found} != {expected}",
            path.endpoint,
            path.analysis
        );
    }
}

/// The terms between the capture time and the required time, in order,
/// against `expected` within the tolerance.
#[track_caller]
fn assert_terms(path: &sta::Path, expected: &[Adjustment]) {
    let agree = path.adjustments.len() == expected.len()
        && path.adjustments.iter().zip(expected).all(|(found, term)| {
            std::mem::discriminant(found) == std::mem::discriminant(term)
                && near(found.signed(), term.signed())
        });
    assert!(
        agree,
        "{} {}: {:?} != {expected:?}",
        path.endpoint, path.analysis, path.adjustments
    );
}

/// The slack of every pin with a setup or a hold check is the slack of the
/// path reported to it, so the backward pass reads the same credit as the
/// path search. A path reported on a later cycle than it was timed on
/// states its arrival and required time on that cycle, so only the slack
/// is compared pin by pin.
#[track_caller]
fn assert_pin_slacks(result: &TimingResult) {
    let checks = result.paths.iter().filter(|path| {
        matches!(
            path.check,
            Some(sta::CheckKind::Setup) | Some(sta::CheckKind::Hold)
        )
    });
    let mut seen = 0;
    for path in checks {
        let pin = result
            .slacks
            .iter()
            .find(|pin| pin.pin == path.endpoint && pin.analysis == path.analysis)
            .unwrap_or_else(|| panic!("no {} slack at {}", path.analysis, path.endpoint));
        assert!(near(pin.slack, path.slack), "{pin:?} against {path:?}");
        seen += 1;
    }
    assert!(seen > 0);
}

/// The slack, the arrival and the required time at `pin` are those of the
/// path reported to it, which is timed on the cycle it is reported on.
#[track_caller]
fn assert_pin_times(result: &TimingResult, pin: &str, analysis: Analysis, times: [f64; 3]) {
    let under = match analysis {
        Analysis::Min => sta::Analysis::Min,
        Analysis::Max => sta::Analysis::Max,
    };
    let at = result
        .slacks
        .iter()
        .find(|at| at.pin == pin && at.analysis == under)
        .unwrap_or_else(|| panic!("no {analysis} slack at {pin}"));
    assert!(
        near(at.arrival, times[0]) && near(at.required, times[1]) && near(at.slack, times[2]),
        "{at:?} against {times:?}"
    );
}

/// The source latency of the reference a reported input path counts from,
/// which names the launch: 71.2 and 79.35 ps for `ga` early and late, 75
/// for the virtual `v`, and none for the primary `m`.
#[track_caller]
fn assert_launch(path: &PathReport, latency: Option<f64>) {
    let found = path
        .launch_reference
        .as_ref()
        .map(|launch| launch.latency_ps)
        .unwrap_or_else(|| panic!("missing launch at {} {}", path.endpoint, path.analysis));
    let expected = latency.unwrap_or(0.0);
    assert!(
        near(found, expected),
        "{} {}: launch latency {found} != {expected}",
        path.endpoint,
        path.analysis
    );
}

/// The rows of the issue: `ga` reaches `ckmux/Z` at 71.2 ps early through
/// `bufa` and at 79.35 ps late through `invb`, launches `din` into `ffa`,
/// and clocks `ffa` itself. The 8.15 ps are given back once, before the
/// library check: off the hold requirement and onto the setup one, which
/// takes the false hold violation away. `ffp` is clocked by the master,
/// whose path to it is the same early and late, and is given nothing.
#[test]
fn a_generated_reference_gives_back_the_insertion_it_shares_with_the_capture() -> R<()> {
    let (report, result) = analyze("mux", true)?;
    for (analysis, times, latency, credit, check) in [
        (
            Analysis::Min,
            [76.2, 76.2, 0.0],
            71.2,
            Adjustment::HoldReconvergence(8.15),
            HOLD,
        ),
        (
            Analysis::Max,
            [84.35, 166.35, 82.0],
            79.35,
            Adjustment::SetupReconvergence(8.15),
            SETUP,
        ),
    ] {
        let path = reported(&report, "ffa/D", analysis)?;
        assert_eq!(path.startpoint, "din");
        assert_path(path, "ga", times);
        assert_launch(path, Some(latency));
        // Exactly one signed term, stated before the library check.
        let terms: Vec<_> = path
            .adjustments
            .iter()
            .map(|term| (term.label.as_str(), term.delay_ps))
            .collect();
        assert_eq!(terms.len(), 2, "{analysis}: {terms:?}");
        assert_eq!(terms[0].0, CREDIT);
        assert!(near(terms[0].1, credit.signed()), "{analysis}: {terms:?}");
        assert_terms(timed(&result, "ffa/D", analysis)?, &[credit, check]);
        assert_pin_times(&result, "ffa/D", analysis, times);
    }
    for (analysis, times, check) in [
        (Analysis::Min, [76.2, 29.2, 47.0], HOLD),
        (Analysis::Max, [84.35, 111.2, 26.85], SETUP),
    ] {
        let path = reported(&report, "ffp/D", analysis)?;
        assert_eq!(path.startpoint, "din");
        assert_path(path, "m", times);
        assert!(path.adjustments.iter().all(|term| term.label != CREDIT));
        assert_terms(timed(&result, "ffp/D", analysis)?, &[check]);
    }
    assert_pin_slacks(&result);
    Ok(())
}

/// The input and output references stop before the driving cell on gclock.
/// Its 6.9 ps late delay belongs to the register clock path alone.
#[test]
fn a_clock_port_driver_cannot_hide_a_hold_violation_or_change_the_winning_input() -> R<()> {
    let source = fs::read_to_string(verilog("driven_clock")?)?;
    let base = fs::read_to_string(data("driven_clock.sdc"))?;
    let competing = format!(
        "{base}\ncreate_clock -name v -period 100\n\
         set_input_delay 12 -clock v -add_delay [get_ports d]\n"
    );
    for (text, enabled, setup) in [
        (&base, true, [6.0, 87.0, 81.0]),
        (&base, false, [6.0, 87.0, 81.0]),
        (&competing, true, [12.0, 87.0, 75.0]),
    ] {
        let (report, result) = analyze_design(&source, text, enabled)?;
        for (analysis, times, check) in [
            (Analysis::Min, [6.0, 11.9, -5.9], HOLD),
            (Analysis::Max, setup, SETUP),
        ] {
            assert_path(reported(&report, "capture/D", analysis)?, "g", times);
            assert_terms(timed(&result, "capture/D", analysis)?, &[check]);
            for pin in ["d", "capture/D"] {
                assert_pin_times(&result, pin, analysis, times);
            }
        }
    }
    Ok(())
}

/// The source spread is 3 ps even when the driver adds 6.9 ps to the
/// late edge or delays the early edge by exactly 3 ps, hiding the spread.
#[test]
fn the_source_latency_before_the_driver_sets_the_credit_on_both_clock_paths() -> R<()> {
    let source = fs::read_to_string(verilog("driven_clock")?)?;
    let late = format!(
        "{}\nset_clock_latency -source -early 1 [get_clocks g]\n\
         set_clock_latency -source -late 4 [get_clocks g]\n",
        fs::read_to_string(data("driven_clock.sdc"))?
    );
    let early = late
        .replace("-max", "-min")
        .replace("set_load 10", "set_load 3.5");
    for (text, hold, setup) in [
        (&late, [7.0, 12.9, -5.9], [10.0, 91.0, 81.0]),
        (&early, [7.0, 6.0, 1.0], [10.0, 94.0, 84.0]),
    ] {
        let (report, result) = analyze_design(&source, text, true)?;
        assert_spread(&report, "capture/D", 3.0)?;
        assert_spread(&report, "q", 3.0)?;
        for (analysis, times) in [(Analysis::Min, hold), (Analysis::Max, setup)] {
            assert_path(reported(&report, "capture/D", analysis)?, "g", times);
            for pin in ["d", "capture/D"] {
                assert_pin_times(&result, pin, analysis, times);
            }
        }
    }
    Ok(())
}

/// The child clock rises on the master's falling edge. Its I/O paths
/// share 1 ps at the source, while the two registers share the full
/// 38 - 31.4 ps at the output of the inverter, including the driver.
#[test]
fn a_child_clock_keeps_the_spread_at_each_shared_pin() -> R<()> {
    let source = "
        module top(input clk, input gclock, input d, output q);
          wire hclk, a;
          INV b (.A(gclock), .ZN(hclk));
          DFF launch (.CK(hclk), .D(d), .Q(a));
          DFF capture (.CK(hclk), .D(a), .Q(q));
        endmodule";
    let text = format!(
        "{}\nset_clock_latency -source -early 1 [get_clocks g]\n\
         set_clock_latency -source -late -rise 4 [get_clocks g]\n\
         set_clock_latency -source -late -fall 2 [get_clocks g]\n\
         create_generated_clock -name h -source [get_ports gclock] -master_clock g \
             -divide_by 1 [get_pins b/ZN]\n\
         set_propagated_clock [get_clocks h]\n",
        fs::read_to_string(data("driven_clock.sdc"))?
    );
    let (report, result) = analyze_design(source, &text, true)?;
    assert_spread(&report, "launch/D", 1.0)?;
    assert_spread(&report, "capture/D", 6.6)?;
    assert_spread(&report, "q", 1.0)?;
    assert_pin_slacks(&result);
    Ok(())
}

/// When the capture branches off at the master port, only the master's
/// source latency is shared. A capture on g shares the buffer as well.
#[test]
fn the_last_shared_pin_can_be_the_driven_master_port() -> R<()> {
    let source = "
        module top(input clk, input d, output q, output qa);
          wire hclk;
          BUF b (.A(clk), .Z(hclk));
          DFF derived (.CK(hclk), .D(d), .Q(qa));
          DFF direct (.CK(clk), .D(d), .Q(q));
        endmodule";
    let text = "
        create_clock -name m -period 100 [get_ports clk]
        set_input_transition 20 [get_ports {clk d}]
        create_generated_clock -name g -source [get_ports clk] -master_clock m -divide_by 1 [get_pins b/Z]
        set_propagated_clock [get_clocks {m g}]
        set_input_delay 6 -clock g [get_ports d]
        set_driving_cell -max -lib_cell BUF -pin Z [get_ports clk]
        set_load 8 [get_nets clk]
        set_clock_latency -source -early 1 [get_clocks m]
        set_clock_latency -source -late 4 [get_clocks m]
        set_output_delay 5 -clock g [get_ports {q qa}]";
    let (report, result) = analyze_design(source, text, true)?;
    assert_spread(&report, "direct/D", 3.0)?;
    assert_spread(&report, "q", 3.0)?;
    assert_spread(&report, "derived/D", 8.625)?;
    assert_spread(&report, "qa", 8.625)?;
    assert_pin_slacks(&result);
    Ok(())
}

/// The same input drives a register and a combinational output. Crediting
/// the latter would turn both 3.15 ps violations into 5 ps of positive slack.
#[test]
fn an_input_delay_earns_credit_at_a_register_but_not_at_a_direct_output() -> R<()> {
    let source = fs::read_to_string(verilog("clock_modes")?)?.replace("ub (.A(qb)", "ub (.A(din)");
    let run = |file| {
        let text = format!(
            "{}\nset_output_delay -min -20 -clock ga [get_ports bout]\n\
            set_output_delay -max 70 -clock ga [get_ports bout]\n",
            fs::read_to_string(data(file))?
        );
        analyze_design(&source, &text, true)
    };
    let (report, result) = run("mux.sdc")?;
    let (competing, pins) = run("mux.competing.sdc")?;
    for (analysis, times, signed) in [
        (Analysis::Min, [96.2, 99.35, -3.15], -8.15),
        (Analysis::Max, [104.35, 101.2, -3.15], 8.15),
    ] {
        let path = reported(&report, "bout", analysis)?;
        assert_eq!(path.startpoint, "din");
        assert_path(path, "ga", times);
        assert!(path.adjustments.iter().all(|term| term.label != CREDIT));
        for pin in ["ub/Z", "bout"] {
            assert_pin_times(&result, pin, analysis, times);
        }
        assert_pin_times(
            &result,
            "ub/A",
            analysis,
            [times[0] - 20.0, times[1] - 20.0, times[2]],
        );
        for pin in ["ffa/D", "cout"] {
            assert!(
                near(credit(reported(&report, pin, analysis)?), signed),
                "{pin} {analysis}"
            );
        }
        // The virtual launch wins at the register. Giving the port credit
        // before path selection would incorrectly let it win at bout too.
        assert_launch(reported(&competing, "ffa/D", analysis)?, Some(75.0));
        assert_path(reported(&competing, "bout", analysis)?, "ga", times);
        assert_pin_times(&pins, "bout", analysis, times);
    }
    Ok(())
}

/// Each launch is given its own credit before the worst is kept. The
/// virtual clock `v`, 75 ps at its source, is the worse launch at `ffa/D`
/// once `ga` is given its 8.15 ps, and has no path to share: it is selected
/// under both analyses, with nothing given back. With the credit switched
/// off `ga` is the worse launch again and pays the spread in full: the
/// uncredited column of the issue, hold violation included.
#[test]
fn the_credit_of_each_launch_counts_before_the_worst_is_chosen() -> R<()> {
    let (report, result) = analyze("mux.competing", true)?;
    for (analysis, times, check) in [
        (Analysis::Min, [80.0, 84.35, -4.35], HOLD),
        (Analysis::Max, [80.0, 158.2, 78.2], SETUP),
    ] {
        let path = reported(&report, "ffa/D", analysis)?;
        assert_path(path, "ga", times);
        assert_launch(path, Some(75.0));
        assert!(path.adjustments.iter().all(|term| term.label != CREDIT));
        assert_terms(timed(&result, "ffa/D", analysis)?, &[check]);
        assert_pin_times(&result, "ffa/D", analysis, times);
    }
    assert_pin_slacks(&result);

    for case in WITHOUT_CREDIT {
        let (report, result) = analyze(case, false)?;
        for (analysis, times, latency, check) in [
            (Analysis::Min, [76.2, 84.35, -8.15], 71.2, HOLD),
            (Analysis::Max, [84.35, 158.2, 73.85], 79.35, SETUP),
        ] {
            let path = reported(&report, "ffa/D", analysis)?;
            assert_path(path, "ga", times);
            assert_launch(path, Some(latency));
            assert!(path.adjustments.iter().all(|term| term.label != CREDIT));
            assert_terms(timed(&result, "ffa/D", analysis)?, &[check]);
            assert_pin_times(&result, "ffa/D", analysis, times);
        }
        assert_pin_slacks(&result);
    }
    Ok(())
}

/// A primary or a virtual clock states a source latency with no pins, and
/// an ideal generated clock times no network: none shares a path with the
/// capture, and `din` gets nothing back at `ffa/D`, which `ga` captures, or
/// at `ffp/D`, which `m` captures. The ideal `ga` keeps the two source
/// latencies of its insertion and pays the 8.15 ps in full.
#[test]
fn a_primary_virtual_or_ideal_generated_reference_gives_nothing_back() -> R<()> {
    for (case, latencies, ffa, ffp) in [
        // The primary m: no latency at the launch.
        (
            "mux.primary",
            [None, None],
            [[5.0, 84.35, -79.35], [5.0, 158.2, 153.2]],
            [[5.0, 29.2, -24.2], [5.0, 111.2, 106.2]],
        ),
        // The ideal ga keeps the insertion latencies of its master.
        (
            "mux.ideal",
            [Some(71.2), Some(79.35)],
            [[76.2, 84.35, -8.15], [84.35, 158.2, 73.85]],
            [[76.2, 29.2, 47.0], [84.35, 111.2, 26.85]],
        ),
        // The virtual v alone.
        (
            "mux.virtual",
            [Some(75.0), Some(75.0)],
            [[80.0, 84.35, -4.35], [80.0, 158.2, 78.2]],
            [[80.0, 29.2, 50.8], [80.0, 111.2, 31.2]],
        ),
    ] {
        let (report, result) = analyze(case, true)?;
        for (endpoint, clock, times) in [("ffa/D", "ga", ffa), ("ffp/D", "m", ffp)] {
            for (analysis, times, latency, check) in [
                (Analysis::Min, times[0], latencies[0], HOLD),
                (Analysis::Max, times[1], latencies[1], SETUP),
            ] {
                let path = reported(&report, endpoint, analysis)?;
                assert_path(path, clock, times);
                assert_launch(path, latency);
                assert!(path.adjustments.iter().all(|term| term.label != CREDIT));
                assert_terms(timed(&result, endpoint, analysis)?, &[check]);
            }
        }
        assert_pin_slacks(&result);
    }
    Ok(())
}

/// The falling edge of `ga` reaches `ckmux/Z` through `invb` early and
/// `bufa` late, 1 ps apart, and that spread comes back at the rise that
/// captures `din`. In `../clock_tree/mux_shared.v` the capture pin of
/// `launch/D` is the source pin of `g` itself, which the master reaches
/// from `a` early and from `b` late: the whole 13.5 ps come back.
#[test]
fn a_falling_reference_and_a_capture_at_the_source_pin_share_the_insertion() -> R<()> {
    let (report, result) = analyze("mux.fall", true)?;
    for (analysis, times, term, check) in [
        (
            Analysis::Min,
            [122.875, 83.35, 39.525],
            Adjustment::HoldReconvergence(1.0),
            HOLD,
        ),
        (
            Analysis::Max,
            [123.875, 159.2, 35.325],
            Adjustment::SetupReconvergence(1.0),
            SETUP,
        ),
    ] {
        let path = reported(&report, "ffa/D", analysis)?;
        assert_path(path, "ga", times);
        assert!(near(credit(path), term.signed()), "{analysis}");
        assert_terms(timed(&result, "ffa/D", analysis)?, &[term, check]);
    }
    assert_pin_slacks(&result);

    let (report, result) = analyze("two_ports", true)?;
    for (analysis, times, term, check) in [
        (
            Analysis::Min,
            [71.6, 26.6, 45.0],
            Adjustment::HoldReconvergence(13.5),
            HOLD,
        ),
        (
            Analysis::Max,
            [85.1, 122.1, 37.0],
            Adjustment::SetupReconvergence(13.5),
            SETUP,
        ),
    ] {
        let path = reported(&report, "launch/D", analysis)?;
        assert_eq!(path.startpoint, "d");
        assert_path(path, "g", times);
        assert!(near(credit(path), term.signed()), "{analysis}");
        assert_terms(timed(&result, "launch/D", analysis)?, &[term, check]);
    }
    assert_pin_slacks(&result);
    Ok(())
}
