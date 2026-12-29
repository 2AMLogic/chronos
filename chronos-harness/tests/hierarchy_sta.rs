//! Hierarchical netlists through `chronos::netlist::link_design`, against the
//! oracle.
//!
//! The designs are under `tests/data/hierarchy/`: nested modules with bus
//! ports, part selects, concatenations, constants and assignments across
//! module boundaries; two clocks and a divider, with a generated clock and
//! false paths through hierarchical pins; and the same registers with SPEF
//! parasitics under hierarchical names. Each case is analyzed and compared
//! with the report OpenSTA 3.1.0 printed for it, captured under
//! `tests/data/opensta/hierarchy.<case>.txt`, and with a live run when the
//! `sta` executable is installed. The captures are taken again with
//!
//! ```text
//! OPENSTA_BIN=/path/to/sta cargo test -p chronos-harness --test hierarchy_sta -- --ignored
//! ```
//!
//! The SPEF compared with the oracle has no resistance, so that its nets are
//! capacitances: no delay calculator of the program uses the wire model of
//! `chronos::sta` (`spef_sta.rs`). Resistive hierarchical nets are checked
//! through SDF instead, which the program reads back.
//!
//! The SPEF files name a wire that crosses a module boundary by its name in
//! the top module, `gck` rather than `u_div/gck`. OpenSTA 3.1.0 reads a
//! block under the lower name without an error and leaves the wire without
//! it; `chronos::sta` takes either name.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use chronos::netlist::{link_design, parse};
use chronos::sta::{self, TimingConstraints};
use chronos::{sdc, sdf, spef};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::opensta::{parse_report, OpenSta, StaRun};
use chronos_harness::report::{Analysis, PathReport, TimingReport};
use chronos_harness::{design, fixtures};

type R<T> = Result<T, Box<dyn Error>>;

/// The generated clock of the sequential cases.
const GENERATED: &str = "gclk";

/// The last of the four decimals the oracle prints, in ps and in fF.
const TOLERANCE: Tolerance = Tolerance { ps: 1e-4, ff: 1e-4 };

/// A case: its name, its netlist, its constraints and its parasitics.
type Case = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);

const CASES: [Case; 3] = [
    ("comb", "comb.v", "comb.sdc", None),
    ("seq", "seq.v", "seq.sdc", None),
    ("spef", "seq.v", "spef.sdc", Some("lumped.spef")),
];

fn data(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/hierarchy")
        .join(file)
}

fn capture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/opensta")
        .join(format!("hierarchy.{name}.txt"))
}

fn run_of((_, verilog, constraints, parasitics): Case) -> StaRun {
    let run = StaRun::new("top")
        .liberty(fixtures::cells())
        .verilog(data(verilog))
        .sdc(data(constraints));
    match parasitics {
        Some(file) => run.spef(data(file)),
        None => run,
    }
}

/// The report of `chronos::sta` on a case, and its SDF file.
fn analyze((_, verilog, constraints, parasitics): Case) -> R<(TimingReport, String)> {
    let library = design::library()?;
    let source = fs::read_to_string(data(verilog))?;
    let netlist = link_design(&parse(&source)?, None, &library)?;
    let text = fs::read_to_string(data(constraints))?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&text, &netlist, &library)?)?;
    let result = match parasitics {
        Some(file) => {
            let parasitics = spef::parse(&fs::read_to_string(data(file))?)?;
            sta::analyze_with_spef(&netlist, &constraints, &parasitics)?
        }
        None => sta::analyze(&netlist, &constraints)?,
    };
    let report = TimingReport::from_sta(&netlist.module, &constraints, &result);
    report.validate()?;
    Ok((report, sdf::write(&netlist, &result.annotations)?))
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

/// Whether the clock of `path` is the generated one at either end.
fn generated(path: &PathReport) -> bool {
    path.clock == GENERATED
        || path
            .points
            .iter()
            .chain(&path.capture_points)
            .any(|point| point.pin.starts_with("u_g/"))
}

/// Compares every endpoint's slack, arrival and required time, and then
/// every number and point of the paths the generated clock has no part in.
/// The rest differ in form: the oracle lists the source path of a generated
/// clock point by point where `chronos::sta` states it as one latency, as in
/// `generated_clocks_sta.rs`.
fn agree(name: &str, native: &TimingReport, oracle: &TimingReport, tolerance: Tolerance) {
    let (ours, theirs) = (endpoints(native), endpoints(oracle));
    assert_eq!(
        ours.keys().collect::<Vec<_>>(),
        theirs.keys().collect::<Vec<_>>(),
        "{name}: the endpoints"
    );
    for (endpoint, values) in &ours {
        for (value, other) in values.iter().zip(&theirs[endpoint]) {
            assert!(
                (value - other).abs() <= tolerance.ps,
                "{name}: {endpoint}: slack, arrival and required {values:?}, the oracle {:?}",
                theirs[endpoint]
            );
        }
    }
    let rest = |report: &TimingReport| {
        let mut report = report.clone();
        report.paths.retain(|path| !generated(path));
        report.endpoints.retain(|endpoint| {
            report
                .paths
                .iter()
                .any(|path| path.endpoint == endpoint.pin)
        });
        report.clocks.retain(|clock| clock.name != GENERATED);
        report
    };
    let differences = compare(&rest(native), &rest(oracle), tolerance);
    assert!(
        differences.is_empty(),
        "{name}: chronos::sta against the oracle, in that order: {differences}"
    );
}

#[test]
fn hierarchical_designs_match_the_captured_oracle_reports() -> R<()> {
    for case in CASES {
        let (native, _) = analyze(case)?;
        let oracle = parse_report(&fs::read_to_string(capture(case.0))?)?;
        oracle.validate()?;
        agree(case.0, &native, &oracle, TOLERANCE);
    }
    Ok(())
}

/// What the cases are there for is in their reports: paths between module
/// instances, under each clock, and none through what is excepted.
#[test]
fn the_cases_time_what_they_claim_to() -> R<()> {
    let (report, _) = analyze(CASES[1])?;
    let between = |from: &str, to: &str| {
        report.paths.iter().any(|path| {
            path.points.iter().any(|point| point.pin == from)
                && path.points.iter().any(|point| point.pin == to)
        })
    };
    let clocks: Vec<&str> = report.clocks.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(clocks, ["clka", "clkb", "gclk"]);
    assert!(between("u_a/r0/Q", "u_b/r0/D"));
    assert!(between("u_a/r1/Q", "u_g/r0/D"));
    // `-through u_b/d[1]`, a pin of a module instance.
    assert!(!between("u_a/r1/Q", "u_b/r1/D"));
    // The ordered stages are a leaf pin, an internal net, and u_g/q[0],
    // whose only load across the module boundary is the dout[0] port.
    assert!(!between("u_g/r0/Q", "dout[0]"));
    // The independent -hold exception through u_g/q[1] leaves setup timed.
    let analyses: Vec<_> = report
        .paths
        .iter()
        .filter(|path| path.endpoint == "dout[1]")
        .map(|path| path.analysis)
        .collect();
    assert_eq!(analyses, [Analysis::Max]);
    assert!(between("u_g/r1/Q", "dout[1]"));
    Ok(())
}

#[test]
fn the_live_oracle_agrees_on_hierarchical_designs() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!("skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle");
        return Ok(());
    };
    for case in CASES {
        let (native, _) = analyze(case)?;
        let oracle = sta.report(&run_of(case))?;
        assert!(oracle.errors.is_empty(), "{}: {:?}", case.0, oracle.errors);
        agree(case.0, &native, &oracle.report, TOLERANCE);
    }
    Ok(())
}

#[test]
fn the_sdf_names_hierarchical_instances_without_escaping_the_divider() -> R<()> {
    let (_, file) = analyze(("", "seq.v", "spef.sdc", Some("resistive.spef")))?;
    assert!(file.contains("(INSTANCE u_a/r0)"), "{file}");
    assert!(
        file.contains("(INTERCONNECT u_div/out/Z u_g/r0/CK "),
        "{file}"
    );
    assert!(!file.contains("\\/"), "{file}");
    Ok(())
}

#[test]
fn the_oracle_reads_back_hierarchical_sdf() -> R<()> {
    let Some(sta) = OpenSta::discover()? else {
        eprintln!("skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle");
        return Ok(());
    };
    let tolerance = Tolerance {
        ps: 0.001,
        ff: 0.001,
    };
    let scratch = Path::new("target").join(format!("chronos-hierarchy-sdf-{}", std::process::id()));
    fs::create_dir_all(&scratch)?;
    let resistive: Case = ("resistive", "seq.v", "spef.sdc", Some("resistive.spef"));
    for case in [CASES[0], CASES[1], CASES[2], resistive] {
        let (native, file) = analyze(case)?;
        let path = scratch.join(format!("{}.sdf", case.0));
        fs::write(&path, file)?;
        // The parasitics still give the loads the report states; the file
        // gives the delays. The slews are not in the file, and on a
        // resistive wire the default calculator of the program degrades
        // them, where `chronos::sta` leaves them; `lumped_cap` does too.
        let mut run = run_of(case).sdf(&path);
        if case.0 == "resistive" {
            run = run.delay_calculator("lumped_cap");
        }
        let oracle = sta.report(&run)?;
        assert!(oracle.errors.is_empty(), "{}: {:?}", case.0, oracle.errors);
        assert!(
            !oracle.warnings.iter().any(|w| w.contains(".sdf")),
            "{}: {:?}",
            case.0,
            oracle.warnings
        );
        agree(case.0, &native, &oracle.report, tolerance);
    }
    fs::remove_dir_all(&scratch)?;
    Ok(())
}

#[test]
#[ignore = "takes the captures again; needs OpenSTA"]
fn capture_the_oracle_reports() -> R<()> {
    let sta = OpenSta::discover()?.ok_or("OpenSTA is not installed")?;
    for case in CASES {
        fs::write(capture(case.0), sta.report_raw(&run_of(case))?)?;
    }
    Ok(())
}
