//! The clock reconvergence pessimism an output delay gives back, through
//! `chronos::sdc` and `chronos::sta`, against the oracle.
//!
//! An output delay that counts from a propagated generated clock has a clock
//! path of its own: the master's insertion path to the pin the generated
//! clock starts at. Where the register that launches the output is clocked
//! through that path too, the late launch and the early reference pay the
//! same pins apart, and the lesser spread at the last pin they share is
//! given back. An output the clock network drives itself has no such launch
//! and is given nothing. Each `.sdc` file under
//! `tests/data/opensta/output_reconvergence/` is analyzed and every endpoint
//! compared under both analyses, within 1e-4 ps, with what OpenSTA 3.1.0
//! printed for it, captured next to the file with
//!
//! ```text
//! OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- --raw \
//!     --top <module> --lib <cells.lib> \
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
const CASES: [(&str, &str); 12] = [
    ("clock_outputs", "clock_outputs"),
    ("latch_output", "latch_output"),
    ("master_launch", "master_launch"),
    ("master_launch.control", "master_launch"),
    ("mux", "clock_modes"),
    ("mux.bounded", "clock_modes"),
    ("mux.competing", "clock_modes"),
    ("mux.ideal", "clock_modes"),
    ("mux.mixed", "clock_modes"),
    ("reg_to_reg", "reg_to_reg"),
    ("two_ports", "top"),
    ("two_ports.competing", "top"),
];

/// The cases captured a second time with the oracle's credit switched
/// off, as `<case>.no_crpr.txt`.
const WITHOUT_CREDIT: [&str; 3] = ["mux.competing", "master_launch", "master_launch.control"];

fn data(file: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/opensta/output_reconvergence")
        .join(file)
}

fn cells(top: &str) -> PathBuf {
    match top {
        "latch_output" => data("../latches/latches.lib"),
        _ => fixtures::cells(),
    }
}

fn verilog(top: &str) -> R<PathBuf> {
    Ok(match top {
        "clock_modes" => data("../clock_modes/clock_modes.v"),
        "clock_outputs" | "latch_output" | "master_launch" => data(&format!("{top}.v")),
        "top" => data("../clock_tree/mux_shared.v"),
        _ => fixtures::by_name(top)
            .ok_or_else(|| format!("no design {top}"))?
            .verilog(),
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
    analyze_text(top_of(case)?, &text, clock_reconvergence)
}

fn analyze_text(
    top: &str,
    text: &str,
    clock_reconvergence: bool,
) -> R<(TimingReport, TimingResult)> {
    analyze_design(
        top,
        &fs::read_to_string(verilog(top)?)?,
        text,
        clock_reconvergence,
    )
}

fn analyze_design(
    top: &str,
    source: &str,
    text: &str,
    clock_reconvergence: bool,
) -> R<(TimingReport, TimingResult)> {
    let library = Library::from_ast(&liberty::parse(&fs::read_to_string(cells(top))?)?)?;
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
            // At a latch D pin OpenSTA requires the opening plus actual
            // borrow. Chronos requires the closing less setup, including
            // the unused borrow (see latches_sta). Outputs agree directly.
            let unused = if let Some(borrow) = p.borrows.last() {
                let Some(ours) = path.borrows.last() else {
                    return false;
                };
                if ours.pin != borrow.pin
                    || !near(ours.borrowed_ps, borrow.borrowed_ps)
                    || !near(ours.limit_ps, borrow.limit_ps)
                {
                    return false;
                }
                borrow.limit_ps - borrow.borrowed_ps
            } else {
                0.0
            };
            p.clock == path.clock
                && near(path.arrival_ps, p.arrival_ps)
                && near(path.required_ps, p.required_ps + unused)
                && near(path.slack_ps, p.slack_ps + unused)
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
fn output_credit_matches_the_captured_oracle_reports() -> R<()> {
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
fn output_credit_matches_the_live_oracle() -> R<()> {
    let Some(sta) = live_oracle()? else {
        return Ok(());
    };
    let run = |case: &str| -> R<StaRun> {
        let top = top_of(case)?;
        Ok(StaRun::new(top)
            .liberty(cells(top))
            .verilog(verilog(top)?)
            .sdc(data(&format!("{case}.sdc"))))
    };
    let runs = CASES
        .iter()
        .map(|(case, _)| (*case, true))
        .chain(WITHOUT_CREDIT.iter().map(|case| (*case, false)))
        .chain(["two_ports", "two_ports.competing", "latch_output"].map(|case| (case, false)));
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

/// The backward pass must apply the same credit as the path search.
#[track_caller]
fn assert_pin_slack(result: &TimingResult, path: &sta::Path, frame: bool) {
    let pin = result
        .slacks
        .iter()
        .find(|pin| pin.pin == path.endpoint && pin.analysis == path.analysis)
        .unwrap_or_else(|| panic!("no {} slack at {}", path.analysis, path.endpoint));
    assert!(near(pin.slack, path.slack), "{pin:?} against {path:?}");
    // The times also agree when the path is reported on the cycle it was timed on.
    if frame {
        assert!(near(pin.arrival, path.arrival), "{pin:?}");
        assert!(near(pin.required, path.required), "{pin:?}");
    }
}

#[track_caller]
fn assert_pin_slacks(result: &TimingResult, frame: bool) {
    let outputs = result
        .paths
        .iter()
        .filter(|path| path.check == Some(sta::CheckKind::Output));
    let mut seen = 0;
    for path in outputs {
        assert_pin_slack(result, path, frame);
        seen += 1;
    }
    assert!(seen > 0);
}

/// The rows of the issue: `ga` reaches `ckmux/Z` at 71.2 ps early and at
/// 79.35 ps late, launches `ffb` and `ffc` and is the reference of `bout`
/// and `cout`. The 8.15 ps are given back once, before the output delay:
/// off the hold requirement and onto the setup requirement.
#[test]
fn a_generated_reference_gives_back_the_insertion_it_shares_with_the_launch() -> R<()> {
    let (report, result) = analyze("mux", true)?;
    for (endpoint, analysis, times) in [
        ("bout", Analysis::Min, [118.924, 65.2, 53.724]),
        ("bout", Analysis::Max, [130.47, 173.35, 42.88]),
        ("cout", Analysis::Min, [117.424, 65.2, 52.224]),
        ("cout", Analysis::Max, [128.97, 173.35, 44.38]),
    ] {
        let path = reported(&report, endpoint, analysis)?;
        assert_path(path, "ga", times);
        let signed = match analysis {
            Analysis::Min => -8.15,
            Analysis::Max => 8.15,
        };
        let terms: Vec<_> = path
            .adjustments
            .iter()
            .map(|term| (term.label.as_str(), term.delay_ps))
            .collect();
        assert_eq!(terms.len(), 2, "{endpoint} {analysis}: {terms:?}");
        assert_eq!(terms[0].0, CREDIT);
        assert!(near(terms[0].1, signed), "{endpoint} {analysis}: {terms:?}");
        assert_eq!(terms[1], ("output external delay", -6.0));
        let credit = match analysis {
            Analysis::Min => Adjustment::HoldReconvergence(8.15),
            Analysis::Max => Adjustment::SetupReconvergence(8.15),
        };
        assert_terms(
            timed(&result, endpoint, analysis)?,
            &[credit, Adjustment::OutputDelay(6.0)],
        );
    }
    assert_pin_slacks(&result, true);
    Ok(())
}

/// Each reference is given its own credit before the worst is kept. The
/// virtual clock `v`, 75 ps late at its source, is the worse reference once
/// `ga` is given its 8.15 ps, and has no path to share. With the credit
/// switched off `ga` is the worse one again and pays the spread in full.
#[test]
fn the_credit_of_each_reference_counts_before_the_worst_is_chosen() -> R<()> {
    let (report, result) = analyze("mux.competing", true)?;
    for (endpoint, analysis, times) in [
        ("bout", Analysis::Min, [118.924, 69.0, 49.924]),
        ("bout", Analysis::Max, [130.47, 169.0, 38.53]),
        ("cout", Analysis::Min, [117.424, 69.0, 48.424]),
        ("cout", Analysis::Max, [128.97, 169.0, 40.03]),
    ] {
        assert_path(reported(&report, endpoint, analysis)?, "v", times);
        assert_terms(
            timed(&result, endpoint, analysis)?,
            &[Adjustment::OutputDelay(6.0)],
        );
    }
    assert_pin_slacks(&result, true);

    let (report, result) = analyze("mux.competing", false)?;
    for (endpoint, analysis, times) in [
        ("bout", Analysis::Min, [118.924, 73.35, 45.574]),
        ("bout", Analysis::Max, [130.47, 165.2, 34.73]),
        ("cout", Analysis::Min, [117.424, 73.35, 44.074]),
        ("cout", Analysis::Max, [128.97, 165.2, 36.23]),
    ] {
        assert_path(reported(&report, endpoint, analysis)?, "ga", times);
        assert_terms(
            timed(&result, endpoint, analysis)?,
            &[Adjustment::OutputDelay(6.0)],
        );
    }
    assert_pin_slacks(&result, true);
    Ok(())
}

/// The same edge of g comes from a early and b late. Its 13.5 ps spread
/// at mux/Z belongs to both sides, including when v competes with g.
#[test]
fn a_generated_clock_shares_its_insertion_across_two_master_ports() -> R<()> {
    for (case, enabled, clock, min, max, spread) in [
        (
            "two_ports",
            true,
            "g",
            [47.35, -38.4, 85.75],
            [66.55, 75.1, 8.55],
            13.5,
        ),
        (
            "two_ports.competing",
            true,
            "v",
            [47.35, -30.0, 77.35],
            [66.55, 70.0, 3.45],
            0.0,
        ),
        (
            "two_ports.competing",
            false,
            "g",
            [47.35, -24.9, 72.25],
            [66.55, 61.6, -4.95],
            0.0,
        ),
    ] {
        let (report, result) = analyze(case, enabled)?;
        for (analysis, times, signed) in
            [(Analysis::Min, min, -spread), (Analysis::Max, max, spread)]
        {
            let path = reported(&report, "q", analysis)?;
            assert_path(path, clock, times);
            assert!(near(credit(path), signed), "{case} {analysis}");
        }
        assert_pin_slacks(&result, true);
    }
    Ok(())
}

/// The enable opens at 46 ps early and 66 ps late. Data at 55 ps still
/// waits for the late opening. Data at 75 ps controls the departure.
#[test]
fn both_latch_departures_use_the_opening_at_an_output() -> R<()> {
    for (enabled, required, y_slack, z_slack, spread) in [
        (true, 71.0, 4.0, -5.0, 20.0),
        (false, 51.0, -16.0, -25.0, 0.0),
    ] {
        let (report, result) = analyze("latch_output", enabled)?;
        for (port, start, arrival, slack) in
            [("y", "latch1", 67.0, y_slack), ("z", "late", 76.0, z_slack)]
        {
            let path = reported(&report, port, Analysis::Max)?;
            assert_eq!(path.startpoint, start);
            assert_path(path, "ga", [arrival, required, slack]);
            assert!(near(credit(path), spread), "{port}");
            let pin = result
                .slacks
                .iter()
                .find(|p| p.pin == port && p.analysis == sta::Analysis::Max)
                .ok_or("missing setup pin slack")?;
            assert!(
                near(pin.arrival, arrival) && near(pin.required, required),
                "{pin:?}"
            );
        }
        // On hold the data and enable can tie in slack at different times.
        assert_pin_slacks(&result, false);
    }
    Ok(())
}

/// A generated clock that is not propagated has no timed network to share:
/// it still takes its source latency from the master's path, and pays the
/// 8.15 ps between the two bounds in full.
#[test]
fn an_ideal_generated_reference_gives_nothing_back() -> R<()> {
    let (report, result) = analyze("mux.ideal", true)?;
    for (endpoint, analysis, times) in [
        ("bout", Analysis::Min, [113.2, 73.35, 39.85]),
        ("bout", Analysis::Max, [124.35, 165.2, 40.85]),
        ("cout", Analysis::Min, [111.7, 73.35, 38.35]),
        ("cout", Analysis::Max, [122.85, 165.2, 42.35]),
    ] {
        assert_path(reported(&report, endpoint, analysis)?, "ga", times);
        assert_terms(
            timed(&result, endpoint, analysis)?,
            &[Adjustment::OutputDelay(6.0)],
        );
    }
    assert_pin_slacks(&result, true);
    Ok(())
}

/// A path delay bound is the requirement itself, and no latency of the
/// reference moves it: the analysis a bound times has no pessimism to give
/// back, and the other analysis of the same output keeps its credit.
#[test]
fn a_bounded_output_gives_nothing_back_under_the_bound() -> R<()> {
    let (report, result) = analyze("mux.bounded", true)?;
    for (endpoint, analysis, times, terms) in [
        (
            "bout",
            Analysis::Max,
            [130.47, 74.0, -56.47],
            [Adjustment::MaxDelay(80.0), Adjustment::OutputDelay(6.0)],
        ),
        (
            "bout",
            Analysis::Min,
            [118.924, 65.2, 53.724],
            [
                Adjustment::HoldReconvergence(8.15),
                Adjustment::OutputDelay(6.0),
            ],
        ),
        (
            "cout",
            Analysis::Min,
            [117.424, 4.0, 113.424],
            [Adjustment::MinDelay(10.0), Adjustment::OutputDelay(6.0)],
        ),
        (
            "cout",
            Analysis::Max,
            [128.97, 173.35, 44.38],
            [
                Adjustment::SetupReconvergence(8.15),
                Adjustment::OutputDelay(6.0),
            ],
        ),
    ] {
        assert_path(reported(&report, endpoint, analysis)?, "ga", times);
        assert_terms(timed(&result, endpoint, analysis)?, &terms);
    }
    assert_pin_slacks(&result, false);
    Ok(())
}

/// One output for each kind of reference, with the master 1 ps early and
/// 3 ps late at its source, so `ga` reaches `ckmux/Z` 10.15 ps apart.
#[test]
fn the_credit_follows_the_reference_edge_and_the_clocks_that_share_the_path() -> R<()> {
    let (report, result) = analyze("mux.mixed", true)?;
    // The uncertainty of the reference is stated first, then the credit.
    // Of the two references of bout, the half of ga is the worse one early
    // and ga itself late; either shares the whole insertion of ga.
    for (endpoint, analysis, clock, slack, terms) in [
        (
            "bout",
            Analysis::Min,
            "gd",
            21.524,
            vec![
                Adjustment::HoldReconvergence(10.15),
                Adjustment::OutputDelay(6.0),
            ],
        ),
        (
            "bout",
            Analysis::Max,
            "ga",
            40.88,
            vec![
                Adjustment::SetupUncertainty(2.0),
                Adjustment::SetupReconvergence(10.15),
                Adjustment::OutputDelay(6.0),
            ],
        ),
        // The falling edge of ga reaches ckmux/Z 3 ps apart: 67.875 ps
        // through bufa and 68.875 ps through invb, and the 2 ps of the
        // master's source latency. The rising edge that launches is
        // 10.15 ps apart there, and the lesser of the two comes back.
        (
            "cout",
            Analysis::Min,
            "ga",
            102.549,
            vec![
                Adjustment::HoldUncertainty(3.0),
                Adjustment::HoldReconvergence(3.0),
                Adjustment::OutputDelay(6.0),
            ],
        ),
        (
            "cout",
            Analysis::Max,
            "ga",
            -18.095,
            vec![
                Adjustment::SetupUncertainty(2.0),
                Adjustment::SetupReconvergence(3.0),
                Adjustment::OutputDelay(6.0),
            ],
        ),
        // gd launches gout through the divider and ga captures it: the
        // insertion of gd runs through that of ga.
        (
            "gout",
            Analysis::Min,
            "ga",
            81.7448,
            vec![
                Adjustment::HoldUncertainty(3.0),
                Adjustment::HoldReconvergence(10.15),
                Adjustment::OutputDelay(7.0),
            ],
        ),
        (
            "gout",
            Analysis::Max,
            "ga",
            9.846,
            vec![
                Adjustment::SetupUncertainty(2.0),
                Adjustment::SetupReconvergence(10.15),
                Adjustment::OutputDelay(7.0),
            ],
        ),
        // A primary clock has no insertion path: m launches pout 2 ps
        // apart and captures it 2 ps apart, and nothing comes back.
        (
            "pout",
            Analysis::Min,
            "m",
            74.0,
            vec![Adjustment::OutputDelay(5.0)],
        ),
        (
            "pout",
            Analysis::Max,
            "m",
            19.0,
            vec![Adjustment::OutputDelay(5.0)],
        ),
    ] {
        let path = reported(&report, endpoint, analysis)?;
        assert_eq!(path.clock, clock, "{endpoint} {analysis}");
        assert!(
            near(path.slack_ps, slack),
            "{endpoint} {analysis}: {}",
            path.slack_ps
        );
        assert_terms(timed(&result, endpoint, analysis)?, &terms);
    }
    // The falling reference is reported a cycle from where it was timed.
    assert_pin_slacks(&result, false);
    Ok(())
}

/// `ga` is 4 ps apart at `b0/Z` and the reference of every output. The
/// clock network drives four of them itself: `ga` forwarded and gated, its
/// master from a branch beside it, and its half. Each crosses pins of the
/// insertion path of `ga` and still pays the 4 ps in full, as OpenSTA 3.1.0
/// has it: at `mout` the credit would hide a hold violation. `dout`, which
/// a register on the same network launches, is given them back, and so is
/// the check at `fk/D`, a register data pin that `ga` drives.
#[test]
fn an_output_the_clock_network_drives_gives_nothing_back() -> R<()> {
    let (report, result) = analyze("clock_outputs", true)?;
    for (endpoint, min, max) in [
        ("ckout", [45.2, 23.8, 21.4], [99.2, 119.8, 20.6]),
        ("gateout", [39.3, 23.8, 15.5], [97.2, 119.8, 22.6]),
        ("mout", [21.0, 23.8, -2.8], [75.0, 119.8, 44.8]),
        ("divout", [195.606, 123.8, 71.806], [102.606, 119.8, 17.194]),
    ] {
        for (analysis, times) in [(Analysis::Min, min), (Analysis::Max, max)] {
            assert_path(reported(&report, endpoint, analysis)?, "ga", times);
            assert_terms(
                timed(&result, endpoint, analysis)?,
                &[Adjustment::OutputDelay(6.0)],
            );
        }
    }
    for (analysis, times, credit) in [
        (
            Analysis::Min,
            [95.606, 19.8, 75.806],
            Adjustment::HoldReconvergence(4.0),
        ),
        (
            Analysis::Max,
            [102.606, 123.8, 21.194],
            Adjustment::SetupReconvergence(4.0),
        ),
    ] {
        assert_path(reported(&report, "dout", analysis)?, "ga", times);
        assert_terms(
            timed(&result, "dout", analysis)?,
            &[credit, Adjustment::OutputDelay(6.0)],
        );
    }
    for (analysis, slack, signed) in [(Analysis::Min, -26.9, -4.0), (Analysis::Max, 62.5, 4.0)] {
        let path = reported(&report, "fk/D", analysis)?;
        assert!(near(path.slack_ps, slack), "{analysis}: {}", path.slack_ps);
        assert!(near(credit(path), signed), "{analysis}: {path:?}");
    }
    assert_pin_slacks(&result, true);
    Ok(())
}

/// `reg_to_reg` with a generated clock on the buffer that clocks `ff2`: the
/// source latency of `clk`, 8 ps early and 12 ps late, is on the launch of
/// `ff2` and on the reference of `dout` alike, and the 4 ps come back after
/// the uncertainty. Under the fixture's own constraints `clk` is the
/// reference, which has no insertion path: `dout` keeps paying the 4 ps
/// there, and the check between the registers is given them back as before.
#[test]
fn a_generated_reference_on_a_clock_buffer_gives_back_the_source_latency_spread() -> R<()> {
    let (report, result) = analyze("reg_to_reg", true)?;
    for (analysis, times, terms) in [
        (
            Analysis::Min,
            [69.275, 28.3, 40.975],
            [
                Adjustment::HoldReconvergence(4.0),
                Adjustment::OutputDelay(6.0),
            ],
        ),
        (
            Analysis::Max,
            [76.275, 132.3, 56.025],
            [
                Adjustment::SetupReconvergence(4.0),
                Adjustment::OutputDelay(6.0),
            ],
        ),
    ] {
        assert_path(reported(&report, "dout", analysis)?, "ga", times);
        assert_terms(timed(&result, "dout", analysis)?, &terms);
    }
    assert_pin_slacks(&result, true);

    // Without the credit the slacks are the 36.975 and 52.025 ps of the
    // issue.
    let (report, _) = analyze("reg_to_reg", false)?;
    assert_path(
        reported(&report, "dout", Analysis::Min)?,
        "ga",
        [69.275, 32.3, 36.975],
    );
    assert_path(
        reported(&report, "dout", Analysis::Max)?,
        "ga",
        [76.275, 128.3, 52.025],
    );

    let fixture = fixtures::by_name("reg_to_reg").ok_or("no reg_to_reg fixture")?;
    let primary = fs::read_to_string(fixture.dir().join("clocks/source_latency_early_late.sdc"))?;
    let (report, result) = analyze_text("reg_to_reg", &primary, true)?;
    assert_path(
        reported(&report, "dout", Analysis::Min)?,
        "clk",
        [69.275, -1.0, 70.275],
    );
    assert_path(
        reported(&report, "dout", Analysis::Max)?,
        "clk",
        [76.275, 93.0, 16.725],
    );
    assert_terms(
        timed(&result, "dout", Analysis::Min)?,
        &[
            Adjustment::HoldUncertainty(7.0),
            Adjustment::OutputDelay(20.0),
        ],
    );
    assert_terms(
        timed(&result, "dout", Analysis::Max)?,
        &[
            Adjustment::SetupUncertainty(5.0),
            Adjustment::OutputDelay(10.0),
        ],
    );
    assert_terms(
        timed(&result, "ff2/D", Analysis::Max)?,
        &[
            Adjustment::SetupUncertainty(5.0),
            Adjustment::SetupReconvergence(4.0),
            Adjustment::Setup(11.8775),
        ],
    );
    assert_path(
        reported(&report, "ff2/D", Analysis::Min)?,
        "clk",
        [106.465, 44.851, 61.614],
    );
    Ok(())
}

/// Check the path, the presence and sign of its credit, and the pin slack
/// for both register and output endpoints of master_launch.
fn assert_master_path(
    (report, result): &(TimingReport, TimingResult),
    endpoint: &str,
    analysis: Analysis,
    clock: &str,
    times: [f64; 3],
    signed: f64,
) -> R<()> {
    let path = reported(report, endpoint, analysis)?;
    assert_path(path, clock, times);
    let count = path
        .adjustments
        .iter()
        .filter(|term| term.label == CREDIT)
        .count();
    assert_eq!(count, usize::from(signed != 0.0), "{endpoint} {analysis}");
    assert!(near(credit(path), signed), "{endpoint} {analysis}");
    assert_pin_slack(result, timed(result, endpoint, analysis)?, false);
    Ok(())
}

/// The early rise of ga uses the master rise through bufa. Its late rise
/// uses the master fall through invb. In the base case, the fall of ga
/// selects the other master transition in each analysis.
#[test]
fn a_primary_launch_shares_a_generated_capture_across_master_edges() -> R<()> {
    let base = analyze("master_launch", true)?;
    let control = analyze("master_launch.control", true)?;
    for (run, hold_credit) in [(&base, true), (&control, false)] {
        for (endpoint, hold, setup, hold_term, setup_term) in [
            (
                "ffb/D",
                [54.85, 83.9, -29.05],
                [59.85, 162.325, 102.475],
                Adjustment::Hold(3.55),
                Adjustment::Setup(11.875),
            ),
            (
                "pout",
                [72.0, 75.35, -3.35],
                [77.0, 169.2, 92.2],
                Adjustment::OutputDelay(5.0),
                Adjustment::OutputDelay(5.0),
            ),
        ] {
            let min = timed(&run.1, endpoint, Analysis::Min)?;
            let max = timed(&run.1, endpoint, Analysis::Max)?;
            if hold_credit {
                assert_master_path(run, endpoint, Analysis::Min, "ga", hold, -2.0)?;
                assert_terms(min, &[Adjustment::HoldReconvergence(2.0), hold_term]);
            } else {
                // The control selects the master rise on both early paths.
                let uncredited = [hold[0], hold[1] + 2.0, hold[2] - 2.0];
                assert_master_path(run, endpoint, Analysis::Min, "ga", uncredited, 0.0)?;
                assert_terms(min, &[hold_term]);
            }
            assert_master_path(run, endpoint, Analysis::Max, "ga", setup, 2.0)?;
            assert_terms(max, &[Adjustment::SetupReconvergence(2.0), setup_term]);
        }
        assert_pin_slacks(&run.1, true);
    }
    Ok(())
}

#[test]
fn disabling_credit_keeps_both_master_launch_cases_at_the_unadjusted_times() -> R<()> {
    for case in ["master_launch", "master_launch.control"] {
        let run = analyze(case, false)?;
        for (endpoint, analysis, times) in [
            ("ffb/D", Analysis::Min, [54.85, 85.9, -31.05]),
            ("ffb/D", Analysis::Max, [59.85, 160.325, 100.475]),
            ("pout", Analysis::Min, [72.0, 77.35, -5.35]),
            ("pout", Analysis::Max, [77.0, 167.2, 90.2]),
        ] {
            assert_master_path(&run, endpoint, analysis, "ga", times, 0.0)?;
        }
        assert_pin_slacks(&run.1, true);
    }
    Ok(())
}

// OpenSTA 3.1.0 measurements on variants of the same design. Only the
// indicated constraints or connections change in each run.
const MASTER: &str = include_str!("data/opensta/output_reconvergence/master_launch.sdc");
const CONTROL: &str = include_str!("data/opensta/output_reconvergence/master_launch.control.sdc");
const DESIGN: &str = include_str!("data/opensta/output_reconvergence/master_launch.v");

fn mux_clocks(base: &str, target: &str, edges: &str) -> String {
    let base = base
        .replace("-period 100", "-period 54")
        .replace("[get_pins ckmux/Z]", "[get_pins ffb/CK]")
        .replace("-master_clock ga", "-master_clock m");
    format!(
        "{base}create_generated_clock -name k -source [get_ports clk] \
         -master_clock m {edges} [get_pins {target}]\n\
         set_propagated_clock [get_clocks k]\n\
         set_output_delay -min -37 -clock ga [get_ports cout]\n"
    )
}

/// The late rise of ga reaches ckmux/Z from a master fall. Its early
/// counterpart there needs a rising mux output too. Starting k on the
/// inverter takes that path away from m. Starting it at ffc/CK leaves
/// both master transitions on the mux output for both insertions.
#[test]
fn a_generated_clock_on_one_mux_branch_changes_the_shared_master_arrivals() -> R<()> {
    for (base, target, edges, capture, spread) in [
        (MASTER, "invb/ZN", "-divide_by 1", "m", 0.0),
        (MASTER, "ffc/CK", "-divide_by 1", "k", 2.0),
        // Neither early insertion retains the master fall in the
        // control. Explicit edges on k retain it on the falling mux
        // output, and the ordinary path supplies the required rise.
        (CONTROL, "ffc/CK", "-divide_by 1", "k", 0.0),
        (CONTROL, "ffc/CK", "-edges {1 2 3}", "k", 1.0),
    ] {
        let text = mux_clocks(base, target, edges);
        for enabled in [true, false] {
            let run = analyze_text("master_launch", &text, enabled)?;
            let credit = if enabled { spread } else { 0.0 };
            assert_master_path(
                &run,
                "ffc/D",
                Analysis::Max,
                capture,
                [114.85, 114.35 + credit, -0.5 + credit],
                credit,
            )?;
            assert_master_path(
                &run,
                "cout",
                Analysis::Min,
                "ga",
                [118.424, 119.35 - credit, -0.926 + credit],
                -credit,
            )?;
        }
    }
    Ok(())
}

fn two_muxes() -> String {
    DESIGN
        .replace("wire clk1", "wire m0, c2, d2, clk1")
        .replace(
            "MUX2 ckmux (.A(a), .B(b), .S(sel), .Z(m));",
            "MUX2 ckm0  (.A(a), .B(b), .S(sel), .Z(m0));
  BUF  bufc  (.A(m0), .Z(c2));
  INV  invd  (.A(m0), .ZN(d2));
  MUX2 ckmux (.A(c2), .B(d2), .S(sel), .Z(m));",
        )
}

fn two_mux_clocks(period: u32, ga: &str, k: &str, derate: &str) -> String {
    format!("create_clock -name m -period {period} [get_ports clk]
set_input_transition 20 [get_ports {{clk din sel}}]
set_input_delay 0 -clock m [get_ports {{sel din}}]
create_generated_clock -name ga -master_clock m {ga}
create_generated_clock -name k -source [get_ports clk] -master_clock m {k}
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock m -divide_by 2 [get_pins ffdiv/Q]
set_propagated_clock [get_clocks {{m ga k gd}}]
set_timing_derate -early -clock -cell_delay {derate}
")
}

/// At ckmux/Z the late insertion rises from a master fall. The early
/// route via bufa and invd crosses k. Only the route via invb and bufc
/// is available to the ordinary master. Over-crediting it makes the
/// competing launch from k win and hides a hold violation at ffc/D.
#[test]
fn an_ordinary_counterpart_uses_the_branch_still_on_the_master() -> R<()> {
    let design = two_muxes();
    let clocks = two_mux_clocks(
        102,
        "-source [get_ports clk] -divide_by 2 [get_pins ffc/CK]",
        "-divide_by 1 [get_pins ckmux/B]",
        "0.5 [get_cells bufa]",
    ) + "set_clock_latency -source -late 9 [get_clocks m]\n";
    let uncertain = format!("{clocks}set_clock_uncertainty -hold 10 [get_clocks ga]\n");
    for enabled in [false, true] {
        let spread = if enabled { 9.396 } else { 0.0 };
        let run = analyze_design("master_launch", &design, &uncertain, enabled)?;
        assert_master_path(
            &run,
            "ffc/D",
            Analysis::Min,
            "ga",
            [134.7778, 146.9259 - spread, -12.1481 + spread],
            -spread,
        )?;
        let run = analyze_design("master_launch", &design, &clocks, enabled)?;
        assert_master_path(
            &run,
            "ffd/D",
            Analysis::Min,
            "gd",
            [133.5778, 169.0259 - spread, -35.4481 + spread],
            -spread,
        )?;
    }
    Ok(())
}

/// Without source latency, the two slews at the first mux account for
/// the entire 0.396 ps of credit on the second mux.
#[test]
fn a_selected_counterpart_supplies_its_own_arrival_at_the_second_mux() -> R<()> {
    let design = two_muxes();
    let clocks = |ga| {
        two_mux_clocks(
            100,
            ga,
            "-divide_by 2 [get_pins ckmux/B]",
            "0.7 [get_cells bufa]",
        )
    };
    let base = clocks("-source [get_ports clk] -divide_by 2 [get_pins ffb/CK]");
    let explicit = clocks("-source [get_ports clk] -edges {2 3 4} [get_pins ffb/CK]");
    let via_buffer = clocks("-source [get_pins bufc/A] -edges {2 3 4} [get_pins ffb/CK]");
    for enabled in [false, true] {
        let spread = if enabled { 0.396 } else { 0.0 };
        let run = analyze_design("master_launch", &design, &base, enabled)?;
        assert_master_path(
            &run,
            "ffc/D",
            Analysis::Max,
            "m",
            [156.91, 162.164 + spread, 5.254 + spread],
            spread,
        )?;
        // ga can also retain the early master fall directly. Naming
        // bufc/A forces it to follow the ordinary route to ckmux/Z.
        let retained = analyze_design("master_launch", &design, &via_buffer, enabled)?;
        for result in [&run, &retained] {
            assert_master_path(
                result,
                "ffd/D",
                Analysis::Min,
                "gd",
                [137.6678, 160.0259 - spread, -22.3581 + spread],
                -spread,
            )?;
        }
    }
    // Without the restriction ga retains the earlier route through k.
    // The credit on m is now large enough that k wins instead.
    let run = analyze_design("master_launch", &design, &explicit, true)?;
    assert_master_path(
        &run,
        "ffd/D",
        Analysis::Min,
        "gd",
        [142.4328, 160.0259, -17.5931],
        0.0,
    )
}

/// The early rise of ga passes through its -source at ckmux/A. With
/// explicit edges its late rise does too, 0.396 ps later. The late rise
/// gd retains through ckmux/B is 11.871 ps later and would hide the
/// violation. With -divide_by 1 the late rise of ga comes from a master
/// fall, so the other insertions have to supply the counterpart.
#[test]
fn an_insertion_pairs_its_own_bounds_through_its_source() -> R<()> {
    for (edges, spread) in [("-edges {1 2 3}", 0.396), ("-divide_by 1", 6.106)] {
        let clocks = two_mux_clocks(
            100,
            &format!("-source [get_pins ckmux/A] {edges} [get_pins ffc/CK]"),
            "-edges {1 2 3} [get_pins ckm0/B]",
            "1.2 [get_cells invd]",
        )
        .replace("-early", "-late");
        for enabled in [false, true] {
            let credit = if enabled { spread } else { 0.0 };
            let run = analyze_design("master_launch", &two_muxes(), &clocks, enabled)?;
            assert_master_path(
                &run,
                "ffc/D",
                Analysis::Max,
                "ga",
                [209.235, 204.014 + credit, -5.221 + credit],
                credit,
            )?;
        }
    }
    Ok(())
}

/// Both bounds of ga pass through invb. The earlier route through bufa
/// belongs to other insertions and cannot widen the spread of its launch.
#[test]
fn a_source_on_the_first_mux_branch_limits_the_launch_credit() -> R<()> {
    let clocks = two_mux_clocks(
        89,
        "-source [get_pins invb/ZN] -edges {1 2 3} [get_pins ffb/CK]",
        "-edges {2 3 4} [get_pins ffc/CK]",
        "1 [get_cells invd]",
    );
    for enabled in [false, true] {
        let credit = if enabled { 0.506 } else { 0.0 };
        let run = analyze_design("master_launch", &two_muxes(), &clocks, enabled)?;
        let path = reported(&run.0, "ffc/D", Analysis::Max)?;
        assert!(near(path.slack_ps, -1.356 + credit), "{path:?}");
        assert!(near(self::credit(path), credit), "{path:?}");
        assert_pin_slack(&run.1, timed(&run.1, "ffc/D", Analysis::Max)?, false);
    }
    Ok(())
}

/// With -edges {2 3 4} the rise of ga comes from a master fall. Its own
/// early rise via bufa and invd does not limit the credit then. The
/// ordinary early rise via invb and bufc supplies it.
#[test]
fn an_inverted_insertion_pairs_with_the_ordinary_arrival() -> R<()> {
    let clocks = two_mux_clocks(
        102,
        "-source [get_pins bufa/Z] -edges {2 3 4} [get_pins ffb/CK]",
        "-divide_by 2 [get_pins ffc/CK]",
        "0.5 [get_cells bufc]",
    ) + "set_timing_derate -late -clock -cell_delay 1.2 [get_cells invb]
set_clock_latency -source -late 3 [get_clocks m]
";
    let run = analyze_design("master_launch", &two_muxes(), &clocks, true)?;
    let path = reported(&run.0, "ffc/D", Analysis::Max)?;
    assert!(near(path.slack_ps, -1.5), "{path:?}");
    assert!(near(credit(path), 9.956), "{path:?}");
    assert_pin_slack(&run.1, timed(&run.1, "ffc/D", Analysis::Max)?, false);
    Ok(())
}

/// An insertion forced through bufa crosses k. Its early rise at
/// ckmux/Z cannot replace the ordinary rise through invb and bufc.
#[test]
fn a_forced_source_does_not_override_an_ordinary_master_arrival() -> R<()> {
    let clocks = two_mux_clocks(
        100,
        "-source [get_pins bufa/Z] -edges {2 3 4} [get_pins ffb/CK]",
        "-edges {2 3 4} [get_pins invd/ZN]",
        "1.1 [get_cells bufc]",
    )
    .replace("-early", "-late")
    .replace("[get_pins ffdiv/CK]", "[get_ports clk]")
        + "set_clock_latency -source -late 3 [get_clocks m]\n";
    let run = analyze_design("master_launch", &two_muxes(), &clocks, true)?;
    assert_master_path(
        &run,
        "ffc/D",
        Analysis::Max,
        "m",
        [206.635, 204.135, -2.5],
        0.121,
    )?;
    assert_master_path(
        &run,
        "ffc/D",
        Analysis::Min,
        "m",
        [199.7678, 177.5299, 22.2379],
        -5.396,
    )
}

/// With k on the first mux, the early fall of ga retains the master
/// fall through ckm0/A. It can still reach the second mux through invd.
/// Cutting that branch entirely makes the wrong launch win at ffd/D.
#[test]
fn an_insertion_can_keep_the_master_through_the_first_mux() -> R<()> {
    let design = two_muxes();
    let clocks = two_mux_clocks(
        100,
        "-source [get_ports clk] -divide_by 1 [get_pins ffb/CK]",
        "-divide_by 1 [get_pins ckm0/A]",
        "1.2 [get_cells bufc]",
    ) + "set_clock_latency -source -late 9 [get_clocks m]\n";
    let run = analyze_design("master_launch", &design, &clocks, true)?;
    assert_master_path(
        &run,
        "ffd/D",
        Analysis::Min,
        "gd",
        [147.7368, 160.0259, -12.2891],
        -9.0,
    )?;
    // Removing the k launch exposes the credit on the master itself.
    let master = clocks + "set_false_path -from [get_clocks k]\n";
    let run = analyze_design("master_launch", &design, &master, true)?;
    assert_master_path(
        &run,
        "ffd/D",
        Analysis::Min,
        "gd",
        [149.5678, 159.5199, -9.9521],
        -9.506,
    )
}

#[test]
fn the_divider_insertion_tracks_the_master_before_its_source_pin() -> R<()> {
    // The early insertion of gd goes through bufa even when k starts
    // there. Seeding gd from the remaining ordinary m path at ffdiv/CK
    // would instead retain a spurious early master fall through invb.
    let text = mux_clocks(CONTROL, "bufa/Z", "-divide_by 1");
    let from_port = text.replace("[get_pins ffdiv/CK]", "[get_ports clk]");
    for sdc in [&text, &from_port] {
        let run = analyze_text("master_launch", sdc, true)?;
        assert_master_path(
            &run,
            "ffc/D",
            Analysis::Max,
            "m",
            [114.85, 96.5, -18.35],
            0.0,
        )?;
    }

    // Moving k to invb leaves the late insertion through that branch
    // intact too, including when timing the divider itself.
    let text = mux_clocks(MASTER, "invb/ZN", "-divide_by 1");
    let run = analyze_text("master_launch", &text, true)?;
    assert_master_path(
        &run,
        "ffd/D",
        Analysis::Min,
        "gd",
        [100.17, 117.968, -17.798],
        0.0,
    )
}

#[test]
fn derating_the_other_insertion_edge_changes_credit_at_the_shared_pin() -> R<()> {
    // Switching the early fall of ga to invb drops the master fall from
    // both early paths, even though the delays at ckbuf/Z are unchanged.
    let early = MASTER.replace("delay 5 -clock", "delay 9 -clock")
        + "set_timing_derate -early -clock -cell_delay 0.9 [get_cells invb]\n";
    let run = analyze_text("master_launch", &early, true)?;
    assert_master_path(&run, "pout", Analysis::Min, "ga", [72.0, 73.35, -1.35], 0.0)?;
    assert_master_path(
        &run,
        "ffb/D",
        Analysis::Min,
        "ga",
        [54.85, 85.9, -31.05],
        0.0,
    )?;
    assert_master_path(&run, "pout", Analysis::Max, "ga", [77.0, 165.2, 88.2], 2.0)?;

    // Switching the late fall to bufa instead drops the master rise late.
    let late = format!("{MASTER}set_timing_derate -late -clock -cell_delay 0.9 [get_cells invb]\n");
    let run = analyze_text("master_launch", &late, true)?;
    assert_master_path(
        &run,
        "pout",
        Analysis::Min,
        "ga",
        [72.0, 72.49, -0.49],
        -2.0,
    )?;
    assert_master_path(&run, "pout", Analysis::Max, "ga", [77.0, 167.2, 90.2], 0.0)
}

#[test]
fn a_generated_launch_uses_its_own_insertion_for_setup() -> R<()> {
    let source = DESIGN.replace("ffq (.CK(clk1), .D(pp)", "ffq (.CK(clk1), .D(qb)");
    let text = CONTROL.replace("-period 100", "-period 102");
    let run = analyze_design("master_launch", &source, &text, true)?;
    assert_master_path(
        &run,
        "ffq/D",
        Analysis::Max,
        "m",
        [116.05, 115.1, -0.95],
        0.0,
    )?;
    assert_master_path(
        &run,
        "ffq/D",
        Analysis::Min,
        "m",
        [102.57, 28.818, 73.752],
        -2.0,
    )
}

#[test]
fn a_divided_reference_uses_the_insertion_of_its_master() -> R<()> {
    let text = CONTROL.replace("-clock ga [get_ports pout]", "-clock gd [get_ports pout]")
        + "set_propagated_clock [get_clocks gd]\n";
    let run = analyze_text("master_launch", &text, true)?;
    assert_master_path(
        &run,
        "pout",
        Analysis::Min,
        "gd",
        [72.0, 109.55, -37.55],
        0.0,
    )?;
    assert_master_path(
        &run,
        "pout",
        Analysis::Max,
        "gd",
        [177.0, 301.07, 124.07],
        2.0,
    )
}

#[test]
fn shifting_the_master_waveform_preserves_credit() -> R<()> {
    let text = CONTROL.replace("-period 100", "-period 100 -waveform {10 60}");
    let run = analyze_text("master_launch", &text, true)?;
    assert_master_path(
        &run,
        "ffb/D",
        Analysis::Min,
        "ga",
        [64.85, 95.9, -31.05],
        0.0,
    )?;
    assert_master_path(&run, "pout", Analysis::Min, "ga", [82.0, 87.35, -5.35], 0.0)?;
    assert_master_path(&run, "pout", Analysis::Max, "ga", [87.0, 179.2, 92.2], 2.0)
}

#[test]
fn an_inverted_capture_uses_the_falling_generated_edge() -> R<()> {
    let source = DESIGN.replace("wire clk1", "wire neg, clk1").replace(
        "DFF  ffb (.CK(m)",
        "INV negclk (.A(m), .ZN(neg));\n  DFF  ffb (.CK(neg)",
    );
    let run = analyze_design("master_launch", &source, CONTROL, true)?;
    assert_master_path(
        &run,
        "ffb/D",
        Analysis::Min,
        "ga",
        [154.85, 151.825, 3.025],
        -2.0,
    )?;
    assert_master_path(
        &run,
        "ffb/D",
        Analysis::Max,
        "ga",
        [59.85, 137.96, 78.11],
        2.0,
    )
}

#[test]
fn a_second_insertion_can_retain_the_missing_transition_at_the_shared_pin() -> R<()> {
    // Only the path to ffp/CK crosses ckbuf/Z on the early master fall.
    for (target, times, signed) in [
        ("ckbuf/A", [72.0, 77.35, -5.35], 0.0),
        ("ffp/CK", [72.0, 76.35, -4.35], -1.0),
    ] {
        let text = format!("{CONTROL}create_generated_clock -name k -source [get_ports clk] \
            -master_clock m -divide_by 1 [get_pins {target}]\nset_propagated_clock [get_clocks k]\n");
        let run = analyze_text("master_launch", &text, true)?;
        assert_master_path(&run, "pout", Analysis::Min, "ga", times, signed)?;
    }
    Ok(())
}

#[test]
fn two_insertions_share_only_the_network_up_to_the_first_generated_source() -> R<()> {
    // k launches ffq. Its insertion ends at ckbuf/A, so the extra
    // 1.21 ps through the derated buffer belongs to separate networks.
    let clocks = format!(
        "{MASTER}create_generated_clock -name k -source [get_ports clk] \
        -master_clock m -divide_by 1 [get_pins ckbuf/A]\nset_propagated_clock [get_clocks k]\n"
    );
    let text =
        format!("{clocks}set_timing_derate -late -clock -cell_delay 1.05 [get_cells ckbuf]\n");
    let run = analyze_text("master_launch", &text, true)?;
    assert_master_path(
        &run,
        "pout",
        Analysis::Min,
        "ga",
        [72.0, 76.56, -4.56],
        -2.0,
    )?;
    assert_master_path(
        &run,
        "pout",
        Analysis::Max,
        "ga",
        [78.21, 169.2, 90.99],
        2.0,
    )?;

    // Both late insertions of ga now use the master fall. The master
    // rise that launches k early has no late counterpart at ckbuf/A.
    let text = format!("{clocks}set_clock_latency -source -late -fall 9 [get_clocks m]\n");
    let run = analyze_text("master_launch", &text, true)?;
    assert_master_path(
        &run,
        "pout",
        Analysis::Min,
        "ga",
        [72.0, 83.35, -11.35],
        0.0,
    )
}

/// Every stage doubles the exception states of the insertion between the
/// master and the -source of gd. They count against the arrival limit
/// like those of the sweep, which keeps four arrivals at most here. The
/// same stages off the way to gd cost the insertion nothing.
#[test]
fn the_insertion_before_a_named_source_keeps_to_the_arrival_limit() -> R<()> {
    let library = Library::from_ast(&liberty::parse(&fs::read_to_string(fixtures::cells())?)?)?;
    let mut stages = String::new();
    let mut commands = String::from(
        "create_clock -name m -period 500 [get_ports clk]
set_input_transition 20 [get_ports {clk din}]
set_input_delay 0 -clock m [get_ports din]
create_generated_clock -name gd -source [get_pins ffdiv/CK] -master_clock m -divide_by 2 [get_pins ffdiv/Q]
set_propagated_clock [get_clocks {m gd}]
",
    );
    for n in 1..=3 {
        let from = if n == 1 {
            "clk".into()
        } else {
            format!("n{}", n - 1)
        };
        stages.push_str(&format!(
            "  wire a{n}, b{n}, n{n};
  BUF ua{n} (.A({from}), .Z(a{n}));
  BUF ub{n} (.A({from}), .Z(b{n}));
  NAND2 ug{n} (.A(a{n}), .B(b{n}), .ZN(n{n}));
"
        ));
        commands.push_str(&format!(
            "set_false_path -through [get_pins ua{n}/Z] -through [get_pins ffdiv/Q]\n"
        ));
    }
    // A plain route to the divider that is deeper than the stages.
    let mut chain = String::new();
    for n in 1..=8 {
        let from = if n == 1 {
            "clk".into()
        } else {
            format!("c{}", n - 1)
        };
        chain.push_str(&format!(
            "  wire c{n};\n  BUF uc{n} (.A({from}), .Z(c{n}));\n"
        ));
    }
    let run = |clock: &str, limit: usize, clock_reconvergence: bool| -> R<_> {
        let source = format!(
            "module top (clk, din);
  input clk, din;
  wire q, r, s;
{stages}{chain}  DFF ffdiv (.CK({clock}), .D(din), .Q(q));
  DFF ffs (.CK(q), .D(din), .Q(r));
  DFF ffn (.CK(n3), .D(din), .Q(s));
endmodule
"
        );
        let parsed = parse(&source)?;
        let netlist = link(&parsed.modules[0], &library)?;
        let constraints = TimingConstraints::try_from(&sdc::parse(&commands, &netlist, &library)?)?;
        let options = AnalysisOptions {
            max_arrivals_per_vertex: limit,
            ..options(clock_reconvergence)
        };
        Ok(sta::analyze_with_options(
            &netlist,
            &constraints,
            None,
            &options,
        ))
    };
    for enabled in [false, true] {
        // The second join keeps four states on each edge.
        let error = run("n3", 4, enabled)?.expect_err("more states than the limit");
        assert!(
            matches!(
                &error,
                sta::StaError::ArrivalBudget { pin, arrivals: 5, limit: 4, .. } if pin == "ug2/ZN"
            ),
            "{error:?}"
        );
        // The last join keeps eight on each edge, which is the most.
        assert!(matches!(
            run("n3", 15, enabled)?,
            Err(sta::StaError::ArrivalBudget { arrivals: 16, .. })
        ));
        assert_eq!(run("n3", 16, enabled)?, run("n3", usize::MAX, enabled)?);
        assert!(run("n3", 16, enabled)?.is_ok());
        assert!(run("c8", 4, enabled)?.is_ok());
    }
    Ok(())
}
