//! Times the SKY130 HD probe block with `chronos::sta` and with OpenSTA,
//! as separate engines on the same Liberty, Verilog and SDC, and compares
//! their least slack per endpoint, or records where an engine stopped.
//!
//! ```text
//! scripts/sky130-probe.sh
//! cargo run --release -p chronos-harness --example sky130_probe -- [--lib <file>]
//!     [--lef <file>]... [--netlist <file>] [--sdc <file>] [--top <module>]
//!     [--no-oracle] [--out <dir>]
//! ```
//!
//! The script fetches the pinned library into `target/pdk/`, checks its
//! SHA-256, and runs this probe from the repository root; the probe itself
//! reads the library wherever `--lib` says and the block from
//! `chronos-harness/probes/sky130/`. It runs `chronos::sta` in this
//! process, stage by stage, and OpenSTA as a child program through the
//! adapter's command file, which it writes to the output directory with a
//! few lines more that have the program print its own peak resident size.
//! A stage that fails stops its engine and is recorded with the diagnostic
//! and the stage; the other engine still runs. When both engines time the
//! block, [`slack_statistics`] matches their endpoints by pin and
//! analysis, at a threshold of 0.01 ps. The result is written to
//! `<out>/probe.json`, with the report of each engine beside it. The files
//! an earlier run left under those names are removed first, and the
//! statistics come from the reports of this run alone. A run locks the
//! output directory, so another on the same one waits for it. An oracle that
//! cannot start is recorded like any other blocker. The result is also
//! summarised on stdout. Times are wall-clock; the peak resident size is
//! `VmHWM` of `/proc/self/status`, on Linux alone.
//!
//! [`slack_statistics`]: chronos_harness::compare::slack_statistics

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse as parse_verilog};
use chronos::sdc;
use chronos::sta::{self, AnalysisOptions, TimingConstraints};
use chronos_harness::compare::{slack_statistics, SlackStatistics};
use chronos_harness::opensta::{diagnostic_records, parse_report, OpenSta, StaRun};
use chronos_harness::report::TimingReport;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Instant;

/// The block's directory in this repository.
const BLOCK: &str = "chronos-harness/probes/sky130";
/// The top module of the block.
const TOP: &str = "chronos_sky130_block";
/// Where the script puts the library.
const LIBRARY: &str = "target/pdk/sky130_fd_sc_hd__tt_025C_1v80.lib";
/// A slack difference above this, in ps, is listed.
const THRESHOLD_PS: f64 = 0.01;
/// The file in the output directory that a run locks.
const LOCK: &str = ".lock";
/// The files a run writes to the output directory.
const ARTIFACTS: [&str; 6] = [
    "probe.json",
    "chronos_report.json",
    "oracle.tcl",
    "oracle_report.txt",
    "oracle_stderr.txt",
    "oracle_report.json",
];

/// What the probe read and what it found.
#[derive(Serialize)]
struct Probe {
    /// The files and the top module the engines were given, as absolute
    /// paths.
    inputs: Inputs,
    /// `chronos::sta`, in this process.
    chronos: Chronos,
    /// OpenSTA as a child program; absent when no executable was found
    /// or `--no-oracle` was given.
    oracle: Option<Oracle>,
    /// The least slacks of the two engines against each other; absent
    /// when an engine did not time the block, in which case no slack
    /// statistic is available.
    slack_statistics: Option<SlackStatistics>,
}

/// Which executable is the oracle.
enum Choice {
    /// The executable given with `--oracle`.
    At(PathBuf),
    /// `OPENSTA_BIN`, else `sta` on the search path; no oracle when
    /// neither is there.
    Discover,
    /// `--no-oracle`.
    None,
}

/// The inputs of the engines.
#[derive(Serialize)]
struct Inputs {
    top: String,
    liberty: PathBuf,
    lef: Vec<PathBuf>,
    verilog: PathBuf,
    sdc: PathBuf,
}

/// A stage of `chronos::sta` that ran.
#[derive(Serialize)]
struct Stage {
    name: &'static str,
    elapsed_ms: f64,
}

/// The totals of a timing report.
#[derive(Serialize)]
struct Summary {
    endpoints: usize,
    worst_negative_slack_ps: f64,
    total_negative_slack_ps: f64,
}

/// What stopped an engine.
#[derive(Serialize)]
struct Blocker {
    /// The stage, or the program for the oracle.
    stage: String,
    /// The diagnostic as the engine or the program stated it.
    diagnostic: String,
}

/// OpenSTA as a child program.
#[derive(Serialize)]
struct Oracle {
    /// The executable, as given.
    executable: String,
    /// The command line the probe ran.
    command: String,
    /// The version the program reported, when it did.
    version: Option<String>,
    /// The exit status, when the program exited with one.
    exit: Option<i32>,
    /// What stopped it, when something did.
    blocker: Option<Blocker>,
    /// The error and warning records the program printed, the most
    /// frequent first.
    diagnostics: Vec<Diagnostic>,
    /// The totals of the report, when the program timed the block.
    result: Option<Summary>,
    /// The elapsed time of the program.
    elapsed_ms: f64,
    /// The peak resident size the program reported for itself, in kB.
    peak_rss_kb: Option<u64>,
}

/// `chronos::sta` in this process.
#[derive(Serialize)]
struct Chronos {
    /// The stages that ran, in order, with their elapsed time.
    stages: Vec<Stage>,
    /// The stage that failed, when one did.
    blocker: Option<Blocker>,
    /// The totals of the report, when the analysis ran.
    result: Option<Summary>,
    /// The elapsed time of the stages together.
    elapsed_ms: f64,
    /// The peak resident size of this process after the analysis, in kB.
    peak_rss_kb: Option<u64>,
}

/// A kind of record the oracle printed.
#[derive(Serialize)]
struct Diagnostic {
    kind: &'static str,
    /// The record with its message left out, such as
    /// `[WARNING ODB-0176]`, or the whole record when it has no code.
    code: String,
    count: usize,
    /// The first record of the kind, as printed.
    first: String,
}

fn main() -> ExitCode {
    let mut lib = PathBuf::from(LIBRARY);
    let mut lefs: Vec<PathBuf> = Vec::new();
    let mut netlist = PathBuf::from(BLOCK).join("sky130_block_netlist.v");
    let mut sdc = PathBuf::from(BLOCK).join("sky130_block.sdc");
    let mut top = TOP.to_owned();
    let mut out = PathBuf::from("target/sky130-probe");
    let mut oracle = Choice::Discover;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--lib" => lib = value().into(),
            "--lef" => lefs.push(value().into()),
            "--netlist" => netlist = value().into(),
            "--sdc" => sdc = value().into(),
            "--top" => top = value(),
            "--out" => out = value().into(),
            "--oracle" => oracle = Choice::At(value().into()),
            "--no-oracle" => oracle = Choice::None,
            other => {
                eprintln!("unknown argument {other:?}");
                return ExitCode::from(2);
            }
        }
    }
    let inputs = Inputs {
        top,
        liberty: lib,
        lef: lefs,
        verilog: netlist,
        sdc,
    };
    println!("{}", summary(&run_probe(inputs, &out, oracle)));
    ExitCode::SUCCESS
}

/// Runs both engines on the inputs, and writes the result and the reports
/// of this run to `out`. The run holds a lock on `out` until it returns, so
/// a second run on the same directory waits instead of replacing the command
/// file or the reports of this one.
fn run_probe(inputs: Inputs, out: &Path, oracle: Choice) -> Probe {
    std::fs::create_dir_all(out).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
    let lock_path = out.join(LOCK);
    let lock = std::fs::File::create(&lock_path)
        .and_then(|file| file.lock().map(|()| file))
        .unwrap_or_else(|e| panic!("{}: {e}", lock_path.display()));
    for artifact in ARTIFACTS {
        let file = out.join(artifact);
        match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                panic!("{}: {e}", file.display())
            }
            _ => {}
        }
    }
    let absolute = |path: &Path| {
        std::fs::canonicalize(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    };
    let inputs = Inputs {
        top: inputs.top,
        liberty: absolute(&inputs.liberty),
        lef: inputs.lef.iter().map(|lef| absolute(lef)).collect(),
        verilog: absolute(&inputs.verilog),
        sdc: absolute(&inputs.sdc),
    };
    let out = absolute(out);

    let (chronos, chronos_report) = time_chronos(&inputs, &out);
    let oracle = match oracle {
        Choice::None => None,
        Choice::At(path) => Some(time_oracle(&OpenSta::from_path(path), &inputs, &out)),
        Choice::Discover => match OpenSta::discover() {
            Ok(found) => found.map(|sta| time_oracle(&sta, &inputs, &out)),
            Err(error) => {
                let executable = std::env::var("OPENSTA_BIN").unwrap_or_default();
                let oracle = Oracle::not_started(executable, String::new(), error.to_string());
                Some((oracle, None))
            }
        },
    };
    let (oracle, oracle_report) = match oracle {
        Some((oracle, report)) => (Some(oracle), report),
        None => (None, None),
    };
    let statistics = chronos_report
        .zip(oracle_report)
        .map(|(chronos, oracle)| slack_statistics(&chronos, &oracle, THRESHOLD_PS));
    let probe = Probe {
        inputs,
        chronos,
        oracle,
        slack_statistics: statistics,
    };
    let json = serde_json::to_string_pretty(&probe).unwrap();
    std::fs::write(out.join("probe.json"), &json).unwrap_or_else(|e| panic!("{e}"));
    drop(lock);
    probe
}

impl Oracle {
    /// An oracle that did not run, for the reason given.
    fn not_started(executable: String, command: String, diagnostic: String) -> Self {
        Oracle {
            executable,
            command,
            version: None,
            exit: None,
            blocker: Some(Blocker {
                stage: "launch".to_owned(),
                diagnostic,
            }),
            diagnostics: Vec::new(),
            result: None,
            elapsed_ms: 0.0,
            peak_rss_kb: None,
        }
    }
}

/// The lines that follow the adapter's command file, which have the
/// program state its version and its own peak resident size.
const TRAILER: &str = "\
if {![catch {sta::version} version]} { puts \"CHRONOS_ORACLE_VERSION\\t$version\" }
if {![catch {open /proc/self/status r} status]} {
    set text [read $status]
    close $status
    foreach line [split $text \"\\n\"] {
        if {[string match \"VmHWM:*\" $line]} {
            puts \"CHRONOS_ORACLE_MAXRSS\\t[string trim [string range $line 6 end]]\"
        }
    }
}
";

/// Times the block with `chronos::sta`, stage by stage, and returns the
/// report when the analysis ran.
fn time_chronos(inputs: &Inputs, out: &Path) -> (Chronos, Option<TimingReport>) {
    let mut chronos = Chronos {
        stages: Vec::new(),
        blocker: None,
        result: None,
        elapsed_ms: 0.0,
        peak_rss_kb: None,
    };
    let started = Instant::now();
    // Each stage returns what the next takes, or the diagnostic it stopped
    // with.
    let stages: Result<TimingReport, (&'static str, String)> = (|| {
        let mut stage = |name: &'static str, started: Instant| {
            chronos.stages.push(Stage {
                name,
                elapsed_ms: started.elapsed().as_secs_f64() * 1e3,
            });
        };
        let text = std::fs::read_to_string(&inputs.liberty)
            .map_err(|e| ("liberty_read", format!("{}: {e}", inputs.liberty.display())));
        let (text, started) = match text {
            Ok(text) => (text, Instant::now()),
            Err(stopped) => return Err(stopped),
        };
        let ast = parse_library(&text)
            .map_err(|e| ("liberty_parse", e.to_string()))
            .inspect(|_| stage("liberty_parse", started))?;
        let started = Instant::now();
        let library = Library::from_ast(&ast)
            .map_err(|e| ("liberty_model", e.to_string()))
            .inspect(|_| stage("liberty_model", started))?;
        let started = Instant::now();
        let text = std::fs::read_to_string(&inputs.verilog)
            .map_err(|e| ("netlist_read", format!("{}: {e}", inputs.verilog.display())))?;
        let design = parse_verilog(&text)
            .map_err(|e| ("netlist_parse", e.to_string()))
            .inspect(|_| stage("netlist_parse", started))?;
        let started = Instant::now();
        let module = design.module(&inputs.top).ok_or_else(|| {
            (
                "netlist_link",
                format!("no module {:?} in {}", inputs.top, inputs.verilog.display()),
            )
        })?;
        let netlist = link(module, &library)
            .map_err(|e| ("netlist_link", e.to_string()))
            .inspect(|_| stage("netlist_link", started))?;
        let started = Instant::now();
        let text = std::fs::read_to_string(&inputs.sdc)
            .map_err(|e| ("sdc_read", format!("{}: {e}", inputs.sdc.display())))?;
        let constraints =
            sdc::parse(&text, &netlist, &library).map_err(|e| ("sdc_parse", e.to_string()))?;
        let constraints = TimingConstraints::try_from(&constraints)
            .map_err(|e| ("sdc_constraints", e.to_string()))
            .inspect(|_| stage("sdc", started))?;
        let started = Instant::now();
        let options = AnalysisOptions {
            slew_thresholds: library.slew_thresholds,
            ..AnalysisOptions::default()
        };
        let result = sta::analyze_with_options(&netlist, &constraints, None, &options)
            .map_err(|e| ("sta", e.to_string()))?;
        stage("sta", started);
        Ok(TimingReport::from_sta(
            &netlist.module,
            &constraints,
            &result,
        ))
    })();
    chronos.elapsed_ms = started.elapsed().as_secs_f64() * 1e3;
    chronos.peak_rss_kb = peak_rss_kb();
    let report = match stages {
        Ok(report) => {
            chronos.result = Some(Summary {
                endpoints: report.endpoints.len(),
                worst_negative_slack_ps: report.worst_negative_slack_ps,
                total_negative_slack_ps: report.total_negative_slack_ps,
            });
            let json = report.to_json().expect("serialize the chronos report");
            std::fs::write(out.join("chronos_report.json"), json).expect("write the report");
            Some(report)
        }
        Err((stage, diagnostic)) => {
            chronos.blocker = Some(Blocker {
                stage: stage.to_owned(),
                diagnostic,
            });
            None
        }
    };
    (chronos, report)
}

/// Times the block with OpenSTA as a child program, through the adapter's
/// command file, and returns the report when the program timed the block.
fn time_oracle(sta: &OpenSta, inputs: &Inputs, out: &Path) -> (Oracle, Option<TimingReport>) {
    // The library states clear and preset arcs, which `chronos::sta` times
    // by default; the oracle searches them only when asked, as the run of
    // the async_reset fixture asks it.
    let mut run = StaRun::new(&inputs.top)
        .liberty(&inputs.liberty)
        .verilog(&inputs.verilog)
        .sdc(&inputs.sdc)
        .preset_clear_arcs(true)
        .digits(6);
    for lef in &inputs.lef {
        run = run.lef(lef);
    }
    let mut tcl = run.command_file();
    tcl.push_str(TRAILER);
    let file = out.join("oracle.tcl");
    std::fs::write(&file, &tcl).expect("write the oracle command file");
    let executable = sta.path().to_string_lossy().into_owned();
    let args = ["-no_init", "-no_splash", "-exit", &file.to_string_lossy()];
    let command = format!("{} {}", executable, args.join(" "));
    let started = Instant::now();
    let output = match Command::new(sta.path()).args(args).output() {
        Ok(output) => output,
        Err(error) => {
            let diagnostic = format!("cannot start {executable}: {error}");
            return (Oracle::not_started(executable, command, diagnostic), None);
        }
    };
    let elapsed_ms = started.elapsed().as_secs_f64() * 1e3;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    std::fs::write(out.join("oracle_report.txt"), stdout.as_ref()).expect("write the report");
    std::fs::write(out.join("oracle_stderr.txt"), stderr.as_ref()).expect("write stderr");
    let exit = output.status.code();
    let marker = |prefix: &str| {
        stdout
            .lines()
            .find_map(|line| line.strip_prefix(prefix).map(str::to_owned))
    };
    let version = marker("CHRONOS_ORACLE_VERSION\t");
    let peak_rss_kb = marker("CHRONOS_ORACLE_MAXRSS\t")
        .and_then(|text| text.split_whitespace().next()?.parse().ok());
    let diagnostics = diagnostics(&stdout, &stderr);
    let mut oracle = Oracle {
        executable,
        command,
        version,
        exit,
        blocker: None,
        diagnostics,
        result: None,
        elapsed_ms,
        peak_rss_kb,
    };
    let mut timed = None;
    let errors = oracle
        .diagnostics
        .iter()
        .filter(|d| d.kind == "error")
        .map(|d| d.first.clone())
        .collect::<Vec<_>>();
    if !output.status.success() {
        oracle.blocker = Some(Blocker {
            stage: "opensta".to_owned(),
            diagnostic: match (exit, errors.first()) {
                (_, Some(first)) => first.clone(),
                (Some(code), None) => format!("exited with status {code}"),
                (None, None) => "was terminated by a signal".to_owned(),
            },
        });
    } else if let Some(first) = errors.first() {
        oracle.blocker = Some(Blocker {
            stage: "opensta".to_owned(),
            diagnostic: first.clone(),
        });
    } else {
        match parse_report(&stdout) {
            Ok(report) => {
                oracle.result = Some(Summary {
                    endpoints: report.endpoints.len(),
                    worst_negative_slack_ps: report.worst_negative_slack_ps,
                    total_negative_slack_ps: report.total_negative_slack_ps,
                });
                let json = report.to_json().expect("serialize the oracle report");
                std::fs::write(out.join("oracle_report.json"), json).expect("write the report");
                timed = Some(report);
            }
            Err(error) => {
                oracle.blocker = Some(Blocker {
                    stage: "report_parse".to_owned(),
                    diagnostic: error.to_string(),
                });
            }
        }
    }
    (oracle, timed)
}

/// The error and warning records of a run, counted by code.
fn diagnostics(stdout: &str, stderr: &str) -> Vec<Diagnostic> {
    let mut found: Vec<Diagnostic> = Vec::new();
    for (kind, code, line) in diagnostic_records(stdout).chain(diagnostic_records(stderr)) {
        match found.iter_mut().find(|d| d.kind == kind && d.code == code) {
            Some(seen) => seen.count += 1,
            None => found.push(Diagnostic {
                kind,
                code: code.to_owned(),
                count: 1,
                first: line.to_owned(),
            }),
        }
    }
    found.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.code.cmp(&b.code)));
    found
}

/// The peak resident size of this process in kB, from `VmHWM`.
fn peak_rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
}

/// The result in a few lines.
fn summary(probe: &Probe) -> String {
    let engine =
        |name: &str, result: &Option<Summary>, blocker: &Option<Blocker>| match (result, blocker) {
            (Some(result), _) => format!(
            "{name}: {} endpoints, worst negative slack {:.6} ps, total negative slack {:.6} ps",
            result.endpoints, result.worst_negative_slack_ps, result.total_negative_slack_ps
        ),
            (None, Some(blocker)) => {
                format!(
                    "{name}: stopped at {}: {}",
                    blocker.stage, blocker.diagnostic
                )
            }
            (None, None) => format!("{name}: no report"),
        };
    let mut text = engine("chronos", &probe.chronos.result, &probe.chronos.blocker);
    text.push_str(&format!(
        " ({:.0} ms, peak {})",
        probe.chronos.elapsed_ms,
        size(probe.chronos.peak_rss_kb)
    ));
    for stage in &probe.chronos.stages {
        text.push_str(&format!("\n  {}: {:.1} ms", stage.name, stage.elapsed_ms));
    }
    if let Some(oracle) = &probe.oracle {
        text.push('\n');
        text.push_str(&engine("oracle", &oracle.result, &oracle.blocker));
        text.push_str(&format!(
            " ({:.0} ms, peak {})",
            oracle.elapsed_ms,
            size(oracle.peak_rss_kb)
        ));
    } else {
        text.push_str("\noracle: not run; set OPENSTA_BIN or put sta or openroad on PATH");
    }
    match &probe.slack_statistics {
        Some(statistics) => {
            for analysis in &statistics.analyses {
                text.push_str(&format!(
                    "\n{}: {} matched, max |diff| {:.6} ps, median |diff| {:.6} ps, {} above {} ps",
                    analysis.analysis,
                    analysis.matched,
                    analysis.max_abs_diff_ps,
                    analysis.median_abs_diff_ps,
                    analysis.beyond_threshold.len(),
                    statistics.threshold_ps
                ));
            }
            text.push_str(&format!(
                "\nonly chronos: {}, only oracle: {}",
                statistics.only_left.len(),
                statistics.only_right.len()
            ));
        }
        None => text.push_str("\nslack statistics: unavailable"),
    }
    text
}

/// A size in kB as MiB.
fn size(kb: Option<u64>) -> String {
    kb.map_or("unavailable".to_owned(), |kb| {
        format!("{:.1} MiB", kb as f64 / 1024.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chronos_harness::fixtures;

    fn inv_chain() -> Inputs {
        let fixture = &fixtures::ALL[0];
        Inputs {
            top: fixture.name.to_owned(),
            liberty: fixtures::cells(),
            lef: Vec::new(),
            verilog: fixture.verilog(),
            sdc: fixture.sdc(),
        }
    }

    /// An empty directory of this test's own.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sky130-probe-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An oracle that prints the recorded report of `inv_chain`.
    #[cfg(unix)]
    fn recorded_oracle(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let report = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/inv_chain.txt");
        let script = dir.join("sta");
        std::fs::write(&script, format!("#!/bin/sh\ncat '{}'\n", report.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    #[cfg(unix)]
    #[test]
    fn statistics_come_from_the_reports_of_this_run_alone() {
        let dir = scratch("stale");
        let out = dir.join("out");
        let oracle = recorded_oracle(&dir);

        let first = run_probe(inv_chain(), &out, Choice::At(oracle.clone()));
        assert!(first.slack_statistics.is_some());
        assert!(out.join("oracle_report.json").is_file());

        let skipped = run_probe(inv_chain(), &out, Choice::None);
        assert!(skipped.slack_statistics.is_none());
        assert!(!out.join("oracle_report.json").exists());

        run_probe(inv_chain(), &out, Choice::At(oracle.clone()));
        let mut blocked = inv_chain();
        blocked.top = "absent".to_owned();
        let blocked = run_probe(blocked, &out, Choice::At(oracle));
        assert!(blocked.chronos.blocker.is_some());
        assert!(blocked.slack_statistics.is_none());
        assert!(!out.join("chronos_report.json").exists());

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_oracle_that_cannot_start_leaves_the_chronos_result() {
        let dir = scratch("launch");
        let out = dir.join("out");

        let probe = run_probe(inv_chain(), &out, Choice::At(dir.join("missing")));
        assert!(probe.chronos.result.is_some());
        let oracle = probe.oracle.expect("the oracle is recorded");
        assert_eq!(oracle.blocker.expect("a blocker").stage, "launch");
        assert!(probe.slack_statistics.is_none());
        assert!(out.join("probe.json").is_file());

        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An executable shell script named `sta` in `dir`.
    #[cfg(unix)]
    fn script(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("sta");
        std::fs::write(&script, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    #[cfg(unix)]
    #[test]
    fn a_clock_row_is_not_an_error_of_the_oracle() {
        let dir = scratch("clock-row");
        let report = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/inv_chain.txt");
        let report = std::fs::read_to_string(report)
            .unwrap()
            .replace("vclk", "Error.bus");
        std::fs::write(dir.join("report.txt"), report).unwrap();
        let cat = format!("cat '{}'\n", dir.join("report.txt").display());

        let oracle = script(&dir, &cat);
        let timed = run_probe(inv_chain(), &dir.join("out"), Choice::At(oracle));
        let timed = timed.oracle.expect("the oracle ran");
        assert!(timed.blocker.is_none());
        assert!(timed.diagnostics.is_empty());
        assert!(timed.result.is_some());

        let oracle = script(&dir, &format!("{cat}echo 'Error: no clocks'\n"));
        let failed = run_probe(inv_chain(), &dir.join("out"), Choice::At(oracle));
        let failed = failed.oracle.expect("the oracle ran");
        assert_eq!(
            failed.blocker.expect("a blocker").diagnostic,
            "Error: no clocks"
        );

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn overlapping_runs_on_one_directory_each_keep_their_own_inputs() {
        let dir = scratch("overlap");
        let out = dir.join("out");
        let report = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/inv_chain.txt");
        // The first oracle waits before it reads its command file; each
        // keeps a copy of what it read.
        let oracle = script(
            &dir,
            &format!(
                "cd '{}'\n\
                 if mkdir first 2>/dev/null; then\n\
                 n=first; while [ ! -e release ]; do sleep 0.05; done\n\
                 else n=second; fi\n\
                 cp \"$4\" seen.$n\n\
                 cat '{}'\n",
                dir.display(),
                report.display()
            ),
        );
        let run = |name: &str| {
            let mut inputs = inv_chain();
            let sdc = dir.join(name);
            std::fs::copy(&inputs.sdc, &sdc).unwrap();
            inputs.sdc = sdc;
            let (out, oracle) = (out.clone(), oracle.clone());
            std::thread::spawn(move || run_probe(inputs, &out, Choice::At(oracle)))
        };

        let first = run("first.sdc");
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        while !dir.join("first").exists() {
            assert!(Instant::now() < deadline, "the first oracle did not start");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let second = run("second.sdc");
        // Long enough for a run that does not wait to replace the file.
        std::thread::sleep(std::time::Duration::from_secs(1));
        std::fs::write(dir.join("release"), "").unwrap();

        for (handle, seen, sdc) in [
            (first, "seen.first", "first.sdc"),
            (second, "seen.second", "second.sdc"),
        ] {
            let probe = handle.join().unwrap();
            assert!(probe.slack_statistics.is_some());
            assert!(probe.inputs.sdc.ends_with(sdc));
            let read = std::fs::read_to_string(dir.join(seen)).unwrap();
            assert!(read.contains(sdc), "{seen}: {read}");
        }

        std::fs::remove_dir_all(dir).unwrap();
    }
}
