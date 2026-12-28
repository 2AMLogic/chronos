//! The minimum pulse width and minimum period checks of `chronos::sta`
//! against what OpenSTA 3.1.0 printed for the designs of
//! `tests/data/opensta/clock_limits/`, whose `README.md` derives the numbers
//! and states where the two differ.

use std::error::Error;
use std::path::{Path, PathBuf};

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse};
use chronos::sdc;
use chronos::sta::{self, ClockLimits, LimitStatus, TimingConstraints};
use chronos_harness::opensta::{parse_clock_limits, OpenSta, OracleLimit, StaRun, CRPR_LINE};
use chronos_harness::report::{LimitReport, TimingReport};

type R<T> = Result<T, Box<dyn Error>>;

/// The oracle computes in single precision.
const TOLERANCE: f64 = 2e-4;

/// Each capture: its file, then the library, the design and the constraints
/// it was taken on, and whether the oracle removed no pessimism.
const COMPARED: [(&str, &str, &str, &str, bool); 5] = [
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
];

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/opensta/clock_limits")
        .join(name)
}

fn read(name: &str) -> R<String> {
    Ok(std::fs::read_to_string(data(name))?)
}

fn analyze(library: &str, design: &str, constraints: &str) -> R<ClockLimits> {
    let library = Library::from_ast(&parse_library(&read(&format!("{library}.lib"))?)?)?;
    let verilog = read(&format!("{design}.v"))?;
    let parsed = parse(&verilog)?;
    let netlist = link(parsed.module(design).ok_or("no module")?, &library)?;
    let text = read(&format!("{constraints}.sdc"))?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    let result = sta::analyze(&netlist, &constraints)?;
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
    rows.sort_by(|a, b| (&a.pin, a.kind).cmp(&(&b.pin, b.kind)));
    rows
}

#[track_caller]
fn agree(native: Vec<OracleLimit>, oracle: Vec<OracleLimit>, what: &str) {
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
            assert!((x - y).abs() < TOLERANCE, "{what}: {a:?} against {b:?}");
        }
    }
}

#[test]
fn the_failing_checks_are_the_oracles() -> R<()> {
    for (file, library, design, constraints, _) in COMPARED {
        let oracle = parse_clock_limits(&read(file)?);
        assert!(!oracle.is_empty(), "{file}");
        let limits = analyze(library, design, constraints)?;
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
    let native = violations(&analyze("clock_limits", "clock_limits", "ideal")?);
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
    // limit of 45 ps: an attribute of FFA, and at FFT 20 ps over the 25 ps
    // transition of the source.
    let row = |pin: &str, required, actual| (pin.to_owned(), required, actual);
    assert_eq!(
        native_other,
        [row("fa_n/CK", 45.0, 40.0), row("ft_n/CK", 45.0, 40.0)]
    );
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
    let limits = analyze("all_violate", "clock_limits", "ideal")?;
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

/// By default the oracle gives back clock reconvergence pessimism, on the
/// source latency and on a reconvergent network, which `chronos::sta` does
/// not: its widths are never larger.
#[test]
fn the_oracles_pessimism_removal_is_the_difference() -> R<()> {
    for (file, library, design, constraints, more) in [
        (
            "clock_limits.latency.txt",
            "clock_limits",
            "clock_limits",
            "latency",
            3.0,
        ),
        (
            "all_violate.latency.txt",
            "all_violate",
            "clock_limits",
            "latency",
            3.0,
        ),
        (
            "reconverge.txt",
            "reconverge",
            "reconverge",
            "clock_limits",
            18.0,
        ),
    ] {
        let native = violations(&analyze(library, design, constraints)?);
        let oracle: Vec<_> = parse_clock_limits(&read(file)?);
        assert!(!oracle.is_empty());
        let with_removal = native
            .into_iter()
            .map(|mut row| {
                if row.kind != "period" {
                    row.actual_ps += more;
                    row.slack_ps += more;
                }
                row
            })
            .filter(|row| row.slack_ps < 0.0)
            .collect();
        agree(with_removal, oracle, file);
    }
    Ok(())
}

#[test]
fn the_captures_are_what_the_oracle_prints() -> R<()> {
    let Some(oracle) = OpenSta::discover()? else {
        eprintln!("skipping: OpenSTA is not installed");
        return Ok(());
    };
    let others = [
        (
            "clock_limits.ideal.txt",
            "clock_limits",
            "clock_limits",
            "ideal",
            false,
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
            "all_violate.ideal.txt",
            "all_violate",
            "clock_limits",
            "ideal",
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
    for (file, library, design, constraints, no_crpr) in COMPARED.into_iter().chain(others) {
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
