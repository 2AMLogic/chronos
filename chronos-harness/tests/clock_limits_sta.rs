//! The minimum pulse width and minimum period checks of `chronos::sta`
//! against what OpenSTA 3.1.0 printed for the designs of
//! `tests/data/opensta/clock_limits/`, whose `README.md` derives the numbers
//! and states where the two differ.

mod common;

use common::live_oracle;
use std::error::Error;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, AnalysisOptions, ClockLimits, LimitStatus, TimingConstraints};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::opensta::{parse_clock_limits, OracleLimit, StaRun, CRPR_LINE};
use chronos_harness::report::{LimitReport, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

/// The oracle computes in single precision.
const TOLERANCE: f64 = 2e-4;

/// The tolerance of the captures with `set_min_pulse_width`.
const SDC_TOLERANCE: f64 = 1e-4;

/// The captures with `set_min_pulse_width`, as [`COMPARED`].
const SDC_COMPARED: [Capture; 11] = [
    case("sdc.overlap.txt", "clock_limits", "overlap", false),
    case(
        "sdc.overlap_reversed.txt",
        "clock_limits",
        "overlap_reversed",
        false,
    ),
    case("sdc.pins_only.txt", "no_limits", "overlap", false),
    case("sdc.lower.txt", "clock_limits", "lower", false),
    case("sdc.named.txt", "clock_limits", "named", false),
    case("sdc.latency.txt", "clock_limits", "latency_widths", false),
    case(
        "sdc.latency.no_crpr.txt",
        "clock_limits",
        "latency_widths",
        true,
    ),
    (
        "sdc.reconverge.txt",
        "reconverge",
        "reconverge",
        "reconverge_widths",
        false,
    ),
    (
        "sdc.reconverge.no_crpr.txt",
        "reconverge",
        "reconverge",
        "reconverge_widths",
        true,
    ),
    (
        "sdc.two_clocks.txt",
        "two_clocks",
        "two_clocks",
        "two_clocks",
        false,
    ),
    // Differs from the analysis: see `a_scope_that_states_one_level`.
    case("sdc.partial.txt", "clock_limits", "partial", false),
];

type Capture = (&'static str, &'static str, &'static str, &'static str, bool);

/// A capture of the `clock_limits` design.
const fn case(
    file: &'static str,
    library: &'static str,
    constraints: &'static str,
    no_crpr: bool,
) -> Capture {
    (file, library, "clock_limits", constraints, no_crpr)
}

/// Each capture: its file, then the library, the design and the constraints
/// it was taken on, and whether the oracle removed no pessimism.
const COMPARED: [(&str, &str, &str, &str, bool); 8] = [
    (
        "clock_limits.propagated.txt",
        "clock_limits",
        "clock_limits",
        "clock_limits",
        false,
    ),
    (
        "all_violate.propagated.txt",
        "all_violate",
        "clock_limits",
        "clock_limits",
        false,
    ),
    (
        "clock_limits.latency.no_crpr.txt",
        "clock_limits",
        "clock_limits",
        "latency",
        true,
    ),
    (
        "all_violate.latency.no_crpr.txt",
        "all_violate",
        "clock_limits",
        "latency",
        true,
    ),
    (
        "reconverge.no_crpr.txt",
        "reconverge",
        "reconverge",
        "clock_limits",
        true,
    ),
    (
        "clock_limits.latency.txt",
        "clock_limits",
        "clock_limits",
        "latency",
        false,
    ),
    (
        "all_violate.latency.txt",
        "all_violate",
        "clock_limits",
        "latency",
        false,
    ),
    (
        "reconverge.txt",
        "reconverge",
        "reconverge",
        "clock_limits",
        false,
    ),
];

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/opensta/clock_limits")
        .join(name)
}

fn read(name: &str) -> R<String> {
    Ok(std::fs::read_to_string(data(name))?)
}

/// The analysis of a capture's design, with the pessimism removal as the
/// oracle had it.
fn analyze(library: &str, design: &str, constraints: &str, no_crpr: bool) -> R<ClockLimits> {
    let library = Library::from_ast(&parse_library(&read(&format!("{library}.lib"))?)?)?;
    let verilog = read(&format!("{design}.v"))?;
    let parsed = parse(&verilog)?;
    let netlist = link(parsed.module(design).ok_or("no module")?, &library)?;
    let text = read(&format!("{constraints}.sdc"))?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    let options = AnalysisOptions {
        clock_reconvergence: !no_crpr,
        ..AnalysisOptions::default()
    };
    let result = sta::analyze_with_options(&netlist, &constraints, None, &options)?;
    let report = TimingReport::from_sta(design, &constraints, &result);
    assert_eq!(
        report.clock_limits,
        Some(LimitReport::from(&result.clock_limits))
    );
    Ok(result.clock_limits)
}

/// The failing checks in the form of the oracle's rows.
fn violations(limits: &ClockLimits) -> Vec<OracleLimit> {
    LimitReport::from(limits)
        .checks
        .into_iter()
        .filter(|row| row.slack_ps < 0.0)
        .map(|row| OracleLimit {
            pin: row.pin,
            kind: match row.kind.as_str() {
                "high_pulse" => "high_pulse",
                "low_pulse" => "low_pulse",
                _ => "period",
            },
            required_ps: row.required_ps,
            actual_ps: row.actual_ps,
            slack_ps: row.slack_ps,
        })
        .collect()
}

fn sorted(mut rows: Vec<OracleLimit>) -> Vec<OracleLimit> {
    rows.sort_by(|a, b| {
        (&a.pin, a.kind)
            .cmp(&(&b.pin, b.kind))
            .then(a.required_ps.total_cmp(&b.required_ps))
            .then(a.actual_ps.total_cmp(&b.actual_ps))
    });
    rows
}

#[track_caller]
fn agree(native: Vec<OracleLimit>, oracle: Vec<OracleLimit>, what: &str) {
    agree_within(native, oracle, TOLERANCE, what);
}

#[track_caller]
fn agree_within(native: Vec<OracleLimit>, oracle: Vec<OracleLimit>, tolerance: f64, what: &str) {
    let (native, oracle) = (sorted(native), sorted(oracle));
    let names = |rows: &[OracleLimit]| -> Vec<(String, &str)> {
        rows.iter().map(|r| (r.pin.clone(), r.kind)).collect()
    };
    assert_eq!(names(&native), names(&oracle), "{what}");
    for (a, b) in native.iter().zip(&oracle) {
        for (x, y) in [
            (a.required_ps, b.required_ps),
            (a.actual_ps, b.actual_ps),
            (a.slack_ps, b.slack_ps),
        ] {
            assert!((x - y).abs() < tolerance, "{what}: {a:?} against {b:?}");
        }
    }
}

#[test]
fn the_failing_checks_are_the_oracles() -> R<()> {
    for (file, library, design, constraints, no_crpr) in COMPARED {
        let oracle = parse_clock_limits(&read(file)?);
        assert!(!oracle.is_empty(), "{file}");
        let limits = analyze(library, design, constraints, no_crpr)?;
        assert!(limits.unchecked.is_empty(), "{file}");
        assert_eq!(limits.status(), LimitStatus::Violated);
        agree(violations(&limits), oracle, file);
    }
    Ok(())
}

/// Under an ideal clock the oracle delays the clock by its network in these
/// checks, and `chronos::sta` does not. The periods and the pins on the
/// clock port agree; behind the cells the two fail different pulses.
#[test]
fn an_ideal_clock_differs_behind_the_network_alone() -> R<()> {
    let behind = |row: &OracleLimit| row.kind != "period" && !row.pin.contains("_p/");
    let native = violations(&analyze("clock_limits", "clock_limits", "ideal", false)?);
    let oracle = parse_clock_limits(&read("clock_limits.ideal.txt")?);
    let split = |rows: &[OracleLimit]| -> (Vec<OracleLimit>, Vec<(String, f64, f64)>) {
        let same = rows.iter().filter(|r| !behind(r)).cloned().collect();
        let other = sorted(rows.iter().filter(|r| behind(r)).cloned().collect())
            .into_iter()
            .map(|r| (r.pin, r.required_ps, r.actual_ps))
            .collect();
        (same, other)
    };
    let (native_same, native_other) = split(&native);
    let (oracle_same, oracle_other) = split(&oracle);
    agree(native_same, oracle_same, "ideal");
    // The inverter gives the low pulse the high phase, 40 ps, which fails a
    // limit of 45 ps, an attribute of FFA. FFT's limit is 20 ps over the
    // transition of the ideal clock, 0 ps here whatever the source port
    // states, and passes.
    let row = |pin: &str, required, actual| (pin.to_owned(), required, actual);
    assert_eq!(native_other, [row("fa_n/CK", 45.0, 40.0)]);
    assert_eq!(
        oracle_other,
        [
            row("fa_b/CK", 40.0, 28.0),
            row("fa_n/CK", 45.0, 31.0),
            row("la_b/G", 35.0, 28.0)
        ]
    );
    Ok(())
}

#[test]
fn an_ideal_clock_keeps_the_phases_of_its_waveform() -> R<()> {
    let limits = analyze("all_violate", "clock_limits", "ideal", false)?;
    let oracle = parse_clock_limits(&read("all_violate.ideal.txt")?);
    for check in limits
        .checks
        .iter()
        .filter(|c| c.kind != sta::LimitKind::Period)
    {
        let high = check.kind == sta::LimitKind::HighPulse;
        // The inverter gives the high pulse the low phase.
        let inverted = check.pin.contains("_n/");
        let phase = if high != inverted { 40.0 } else { 60.0 };
        assert!((check.actual - phase).abs() < 1e-9, "{check:?}");
        // The oracle states the delayed widths instead, those of the
        // propagated clock.
        let stated = oracle
            .iter()
            .find(|row| {
                row.pin == check.pin && row.kind == if high { "high_pulse" } else { "low_pulse" }
            })
            .ok_or("no oracle row")?;
        assert_eq!(
            (stated.actual_ps - check.actual).abs() < TOLERANCE,
            check.pin.contains("_p/"),
            "{check:?}"
        );
    }
    Ok(())
}

#[test]
fn the_captures_are_what_the_oracle_prints() -> R<()> {
    let Some(oracle) = live_oracle()? else {
        return Ok(());
    };
    let ideal = [
        (
            "clock_limits.ideal.txt",
            "clock_limits",
            "clock_limits",
            "ideal",
            false,
        ),
        (
            "all_violate.ideal.txt",
            "all_violate",
            "clock_limits",
            "ideal",
            false,
        ),
    ];
    let captures = COMPARED.into_iter().chain(SDC_COMPARED).chain(ideal);
    for (file, library, design, constraints, no_crpr) in captures {
        let mut run = StaRun::new(design)
            .liberty(data(&format!("{library}.lib")))
            .verilog(data(&format!("{design}.v")))
            .sdc(data(&format!("{constraints}.sdc")))
            .clock_limits();
        if no_crpr {
            run = run.without_crpr();
        }
        let printed = oracle.clock_limits_raw(&run)?;
        let captured = read(file)?;
        assert_eq!(captured.contains(CRPR_LINE), no_crpr, "{file}");
        assert_eq!(
            parse_clock_limits(&printed),
            parse_clock_limits(&captured),
            "{file}"
        );
    }
    Ok(())
}

#[test]
fn the_comparator_sees_a_clock_limit_that_differs() -> R<()> {
    let limits = analyze("clock_limits", "clock_limits", "ideal", false)?;
    let mut left = TimingReport::from_paths("top", Vec::new(), Vec::new());
    left.clock_limits = Some(LimitReport::from(&limits));
    let tolerance = Tolerance { ps: 0.0, ff: 0.0 };
    assert!(compare(&left, &left, tolerance).is_empty());

    let mut right = left.clone();
    let stated = right.clock_limits.as_mut().ok_or("no limits")?;
    let row = stated.checks.first_mut().ok_or("no check")?;
    row.required_ps += 30.0;
    row.slack_ps -= 30.0;
    assert_eq!(compare(&left, &right, tolerance).iter().count(), 2);
    let stated = right.clock_limits.as_mut().ok_or("no limits")?;
    stated.checks.remove(0);
    stated.status.push('?');
    assert_eq!(compare(&left, &right, tolerance).iter().count(), 2);

    // A report that states no limits, as an older one, is not held to them.
    right.clock_limits = None;
    assert!(compare(&left, &right, tolerance).is_empty());
    Ok(())
}

#[test]
fn the_failing_checks_under_sdc_widths_are_the_oracles() -> R<()> {
    for (file, library, design, constraints, no_crpr) in SDC_COMPARED {
        if constraints == "partial" {
            continue;
        }
        let oracle = parse_clock_limits(&read(file)?);
        assert!(!oracle.is_empty(), "{file}");
        let limits = analyze(library, design, constraints, no_crpr)?;
        assert!(
            limits.unchecked.is_empty(),
            "{file}: {:?}",
            limits.unchecked
        );
        agree_within(violations(&limits), oracle, SDC_TOLERANCE, file);
    }
    Ok(())
}

fn required(limits: &ClockLimits, pin: &str, kind: sta::LimitKind) -> Vec<(String, f64)> {
    limits
        .checks
        .iter()
        .filter(|check| check.pin == pin && check.kind == kind)
        .map(|check| (check.clock.clone(), check.required))
        .collect()
}

#[test]
fn each_level_takes_the_most_specific_width_that_states_it() -> R<()> {
    use sta::LimitKind::{HighPulse, LowPulse};
    let clk = |width| vec![("clk".to_owned(), width)];
    for constraints in ["overlap", "overlap_reversed"] {
        let limits = analyze("no_limits", "clock_limits", constraints, false)?;
        for (pin, high, low) in [
            ("fa_p/CK", 100.0, 100.0),
            ("ft_p/CK", 120.0, 120.0),
            ("la_p/G", 105.0, 140.0),
            ("fa_b/CK", 112.0, 115.0),
        ] {
            assert_eq!(required(&limits, pin, HighPulse), clk(high), "{pin}");
            assert_eq!(required(&limits, pin, LowPulse), clk(low), "{pin}");
        }
        // The nine clock pins and enables, and neither the buffer's input,
        // which the constraints name, nor the inverter's.
        assert_eq!(limits.checks.len(), 18);
        assert!(limits.checks.iter().all(|c| !c.pin.contains("0/")));
    }
    Ok(())
}

#[test]
fn a_clock_width_leaves_another_clock_alone() -> R<()> {
    let limits = analyze("two_clocks", "two_clocks", "two_clocks", false)?;
    for kind in [sta::LimitKind::HighPulse, sta::LimitKind::LowPulse] {
        let row = |clock: &str, width| (clock.to_owned(), width);
        assert_eq!(required(&limits, "ff_a/CK", kind), [row("clk", 200.0)]);
        assert_eq!(required(&limits, "ff_b/CK", kind), [row("clk2", 100.0)]);
        assert_eq!(
            required(&limits, "ff_or/CK", kind),
            [row("clk", 200.0), row("clk2", 100.0)]
        );
    }
    Ok(())
}

/// The oracle takes the most specific scope that states either level, and the
/// library's limit for a level that scope leaves out. The analysis looks for
/// each level on its own, so the clock's width still holds here.
#[test]
fn a_scope_that_states_one_level() -> R<()> {
    let limits = analyze("clock_limits", "clock_limits", "partial", false)?;
    let oracle = parse_clock_limits(&read("sdc.partial.txt")?);
    let split = |rows: Vec<OracleLimit>| -> (Vec<OracleLimit>, Vec<OracleLimit>) {
        rows.into_iter()
            .partition(|row| row.pin == "fa_b/CK" && row.kind == "high_pulse")
    };
    let (native_other, native) = split(violations(&limits));
    let (oracle_other, oracle) = split(oracle);
    agree_within(native, oracle, SDC_TOLERANCE, "partial");
    assert_eq!(native_other.len(), 1);
    assert_eq!(oracle_other.len(), 1);
    assert_eq!(native_other[0].required_ps, 120.0);
    assert_eq!(oracle_other[0].required_ps, 40.0);
    Ok(())
}

/// What `write_sdc` wrote for constraints on named objects states the same
/// widths.
#[test]
fn exported_widths_give_the_same_checks() -> R<()> {
    for library in ["clock_limits", "no_limits"] {
        let original = analyze(library, "clock_limits", "named", false)?;
        let exported = analyze(library, "clock_limits", "named.exported", false)?;
        assert_eq!(original, exported);
    }
    Ok(())
}
